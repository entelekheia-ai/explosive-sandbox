// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import SwiftUI
import XCTest

@testable import SandboxKit
@testable import SandboxUI

/// What the views do, over made-up data and in a window that is not on the screen.
@MainActor final class ViewTests: XCTestCase {
  private let size = CGSize(width: 760, height: 560)

  /// Class: each place of the menu that can be clicked, in the drawing `menu` of `ShotTests`.
  func testAClickInTheMenuAsksForTheRunThatIsThere() {
    var asked: [String] = []
    let all = MenuView.Actions(
      openRun: { asked.append($0) }, openInOrchard: { asked.append("orchard \($0.localName ?? "")") },
      openHistory: { asked.append("history") }, openSettings: { asked.append("settings") }, openConnect: {}, startSystem: { _ in },
      quit: { asked.append("quit") })
    let drawing = Drawing(menu(.current(Samples.status()), offered: [Samples.name(1)], stop: StopAction(ask: { asked.append("ask \($0)") }), actions: all))
    let height = drawing.size.height
    let places: [(CGPoint, String)] = [
      (CGPoint(x: 200, y: 40), Samples.name(1)), (CGPoint(x: 70, y: 121), "orchard \(Samples.name(1))"),
      (CGPoint(x: 163, y: 121), "ask \(Samples.name(1))"), (CGPoint(x: 48, y: 232), "ask \(Samples.name(2))"),
      (CGPoint(x: 38, y: 403), "ask \(Samples.name(3))"),
      (CGPoint(x: 100, y: 170), Samples.name(2)), (CGPoint(x: 60, y: 367), Samples.name(3)),
      (CGPoint(x: 180, y: 455), Samples.name(14)), (CGPoint(x: 80, y: height - 160), Samples.name(10)),
      (CGPoint(x: 80, y: height - 60), Samples.name(13)), (CGPoint(x: 50, y: height - 18), "history"),
      (CGPoint(x: 240, y: height - 18), "settings"), (CGPoint(x: 294, y: height - 18), "quit"),
    ]
    for (place, expected) in places {
      asked = []
      drawing.click(place)
      XCTAssertEqual(asked, [expected], "\(place)")
    }
  }

  /// Class: Save while something is typed for a list and not in it, which would then be lost.
  func testNothingIsSavedWhileAWordIsTypedAndNotAdded() throws {
    let text = #"{"masks": [".env"]}"#
    let draft = try XCTUnwrap(PolicyDraft(opened: text, applied: text))
    let cases: [(PolicyPart, [PolicyList: Exact], Int)] = [
      (.limits, [.masks: ".npmrc"], 0), (.limits, [.masks: "  "], 1), (.limits, [:], 1),
      // It was typed in the other part, and the save is of both.
      (.permissions, [.masks: ".npmrc"], 0), (.permissions, [:], 1),
    ]
    for (part, pending, count) in cases {
      var saves = 0
      let drawing = Drawing(
        PolicyView(
          part, state: .open(draft), status: .init(canSave: true), actions: policyActions(save: { saves += 1 }),
          pending: .constant(pending)), size: CGSize(width: 580, height: 600))
      drawing.click(CGPoint(x: 540, y: 579))
      XCTAssertEqual(saves, count, "\(part) \(pending)")
    }
  }

  /// The panel is open for as long as the person takes, and the file can be read again meanwhile.
  func testAFolderJoinsTheListAsItIsWhenItIsChosen() throws {
    let text = #"{"projectPaths": ["/a"]}"#
    var draft = try XCTUnwrap(PolicyDraft(opened: text, applied: text))
    let actions = policyActions(edit: { $0(&draft) }) {
      draft.set(.projectPaths, to: ["/a", "/b"])
      return "/c"
    }
    let drawing = Drawing(
      PolicyView(.limits, state: .open(draft), status: .init(), actions: actions, pending: .constant([:])), size: CGSize(width: 580, height: 1900))
    drawing.click(CGPoint(x: 83, y: 556))
    XCTAssertEqual(draft.words(of: .projectPaths), ["/a", "/b", "/c"])
  }

  private func policyActions(
    edit: @escaping ((inout PolicyDraft) -> Void) -> Void = { _ in }, save: @escaping () -> Void = {},
    chooseFolder: @escaping () -> String? = { nil }
  ) -> PolicyView.Actions {
    .init(
      edit: edit, save: save, confirm: { _ in }, keepEditing: {}, reopen: {}, showFile: {}, chooseFolder: chooseFolder)
  }

  /// The two parts of the policy stand in one window. A question shown by each would be taken back by the other.
  func testAQuestionIsAskedOnceInTheSettings() throws {
    let text = #"{"masks": []}"#
    let draft = try XCTUnwrap(PolicyDraft(opened: text, applied: text))
    var isTakenBack = false
    let actions = PolicyView.Actions(
      edit: { _ in }, save: {}, confirm: { _ in }, keepEditing: { isTakenBack = true }, reopen: {}, showFile: {},
      chooseFolder: { nil })
    let drawing = Drawing(
      SettingsTabs(
        state: .open(draft), status: .init(question: .init(kind: .loosens([.asksRegistry]), about: "")), actions: actions
      ) { Text(verbatim: "general") })
    drawing.showUnseen {
      drawing.settle(1)
      XCTAssertEqual(drawing.window.sheets.count, 1)
      XCTAssertFalse(isTakenBack)
    }
  }

  /// In the drawings `menu-stop-asked` and `menu-stop-working` of `ShotTests`.
  func testOnlyAYesStopsARun() {
    var asked: [String] = []
    let name = Samples.name(1)
    func click(_ state: StopModel.State, _ place: CGPoint) -> [String] {
      asked = []
      let action = StopAction(
        states: [name: state], ask: { asked.append("ask \($0)") }, cancel: { asked.append("cancel \($0)") },
        confirm: { asked.append("confirm \($0)") })
      Drawing(menu(.current(Samples.status()), offered: [name], stop: action)).click(place)
      return asked
    }
    XCTAssertEqual(click(.asked, CGPoint(x: 158, y: 191)), ["confirm \(name)"])
    XCTAssertEqual(click(.asked, CGPoint(x: 216, y: 191)), ["cancel \(name)"])
    XCTAssertEqual(click(.stopping, CGPoint(x: 163, y: 121)), [])
  }

  /// Class: each host that a check asks, as `docs/reference/verify.md` has them.
  func testTheNoticeNamesWhoIsAsked() {
    for who in ["registry.npmjs.org", "index.crates.io", "static.crates.io", "the address of each Swift package's repository to its own host"] {
      XCTAssertTrue(VerifyView.notice.contains(who), who)
    }
  }

  /// In the drawings `ran-asked`, `ran-unchecked`, `ran-form-refused`, `ran-form` and `ran-verified` of `ShotTests`.
  func testTheButtonsOfWhatRanDoWhatTheySay() {
    var asked: [String] = []
    let name = "ref:folder:10"
    func click(
      _ place: CGPoint, answers: Answers? = nil, state: VerifyModel.State? = nil, choice: VerifyModel.Choice? = nil,
      form: CertificateModel.State? = nil, texts: CertificateTexts = CertificateTexts()
    ) -> [String] {
      asked = []
      let verify = VerifyAction(
        states: state.map { [name: $0] } ?? [:], choice: choice, verify: { _ in asked.append("verify") },
        answer: { asked.append("answer \($1)") }, cancel: { _ in asked.append("cancel") })
      let certificate = CertificateAction(
        states: form.map { [name: $0] } ?? [:], texts: [name: texts], open: { _ in asked.append("open") },
        save: { asked.append("save \($1)") })
      let run = Samples.run(Samples.ended[0], whatRan: Samples.ran(), answers: answers)
      Drawing(history(run: run, selection: 10, verify: verify, certificate: certificate), size: CGSize(width: 860, height: 900))
        .click(place)
      return asked
    }
    XCTAssertEqual(click(CGPoint(x: 311, y: 385), state: .asked), ["answer registries"])
    XCTAssertEqual(click(CGPoint(x: 392, y: 385), state: .asked), ["answer offline"])
    XCTAssertEqual(click(CGPoint(x: 467, y: 385), state: .asked), ["cancel"])
    XCTAssertEqual(click(CGPoint(x: 296, y: 302)), ["verify"])
    XCTAssertEqual(click(CGPoint(x: 330, y: 330)), [], "a run that was not checked gets no certificate")
    let verified = Samples.answer("verified")
    XCTAssertEqual(click(CGPoint(x: 330, y: 342), answers: verified, choice: .offline), ["open"])
    let texts = CertificateTexts(about: "The build", reading: "It builds.")
    let (form, repository, folder) = (CertificateModel.State.editing(refusal: SaveRefusal("why")), CGPoint(x: 344, y: 528), CGPoint(x: 455, y: 528))
    XCTAssertEqual(click(repository, answers: verified, choice: .offline, form: form, texts: texts), ["save repository"])
    XCTAssertEqual(click(folder, answers: verified, choice: .offline, form: form, texts: texts), ["save chosenFolder"])
    XCTAssertEqual(click(repository, answers: verified, choice: .offline, form: form), [], "nothing was typed")
  }

  /// In the drawing `window-live` of `ShotTests`.
  func testTheWindowOpensInOrchardOnlyARunThatIsOffered() {
    var asked: [String] = []
    for offered in [[], [Samples.name(1)]] as [Set<String>] {
      let action = OrchardAction(offered: offered) { asked.append($0.localName ?? "") }
      let drawing = Drawing(
        history(run: Samples.run(Samples.running[0]), selection: 1, orchard: action), size: size)
      drawing.click(CGPoint(x: 330, y: 81))
      XCTAssertEqual(asked, Array(offered))
    }
  }

  /// The window goes when it is closed, and nothing of SwiftUI's may keep the run it showed.
  func testAWindowThatIsGoneKeepsNothingOfItsRun() {
    final class Token {}
    weak var kept: Token?
    autoreleasepool {
      let token = Token()
      kept = token
      let action = OrchardAction { _ in _ = token }
      let drawing = Drawing(history(run: Samples.run(Samples.ended[0]), selection: 10, orchard: action), size: size)
      drawing.window.contentView = nil
      drawing.settle()
    }
    for _ in 0..<20 where kept != nil { RunLoop.main.run(until: Date().addingTimeInterval(0.05)) }
    XCTAssertNil(kept)
  }

  func testTheMenuIsAsHighAsItsContentAndNeverPastItsLimit() {
    let low = Drawing(menu(.current(Samples.status(holders: [], waiters: [], recent: []))))
    XCTAssertEqual(low.size.width, 320)
    XCTAssertLessThan(low.size.height, 200)
    let many = QueueState.current(
      Samples.status(waiters: (0..<200).map { Samples.entry($0 + 200, "waiter \($0)", elapsed: 1000) }))
    for limit in [300, 700] as [CGFloat] {
      XCTAssertEqual(Drawing(menu(many, maxHeight: limit)).size, CGSize(width: 320, height: limit))
    }
  }

  /// With no run at all there is no list and no timeline, but beside a run a link chose.
  func testAWindowWithNoRunHasNoListAndNoTimeline() {
    let nothing = QueueState.current(Samples.status(holders: [], waiters: [], recent: []))
    func parts(_ state: QueueState, _ selection: String?, _ run: RunState) -> [Int] {
      let drawing = Drawing(
        HistoryView(
          state: state, run: run, selection: selection, now: Samples.now, range: .halfHour, part: .details),
        size: size)
      return [drawing.all(NSSplitView.self).count, drawing.all(NSSegmentedControl.self).count]
    }
    XCTAssertEqual(parts(nothing, nil, .none), [0, 0])
    XCTAssertEqual(parts(nothing, Samples.name(1), .notFound(wasLive: false)), [1, 0])
    XCTAssertEqual(parts(.current(Samples.status()), nil, .none), [1, 1])
  }

  func testTheKeyboardGoesThroughTheListAndARowWithNoRunIsPassedOver() throws {
    var chosen: [String] = []
    var nameless = Samples.ended[1]
    nameless.localName = "../x"
    let status = Samples.status(holders: [], waiters: [], recent: [Samples.ended[0], nameless, Samples.ended[2]])
    let drawing = Drawing(
      HistoryView(
        state: .current(status), run: .none, selection: nil, now: Samples.now, range: .halfHour, part: .details,
        choose: { chosen.append($0) }), size: size)
    let table = try XCTUnwrap(drawing.all(NSTableView.self).first)
    XCTAssertTrue(drawing.window.makeFirstResponder(table))
    for _ in 0..<3 { drawing.type(125, NSDownArrowFunctionKey) }
    XCTAssertEqual(Set(chosen), [Samples.name(10), Samples.name(12)])
  }

  /// Chosen before there is a list, as by a link, and after, as on the timeline.
  func testARunChosenElsewhereIsBroughtIntoTheList() throws {
    func assertSeen(_ drawing: Drawing, line: UInt = #line) throws {
      let table = try XCTUnwrap(drawing.all(NSTableView.self).first)
      XCTAssertGreaterThanOrEqual(table.selectedRow, 0, line: line)
      let row = table.rect(ofRow: table.selectedRow)
      XCTAssertTrue(table.visibleRect.contains(row), line: line)
      // The title of a section stays over the top of the list.
      XCTAssertTrue(table.visibleRect.minY <= 0 || row.minY - table.visibleRect.minY > 28, line: line)
    }
    let first = Drawing(history(selection: 19), size: size)
    first.settle(0.5)
    try assertSeen(first)
    let chosen = Chosen()
    let drawing = Drawing(ChosenView(model: chosen), size: size)
    drawing.settle(0.5)
    for at in [19, 1, 15] {
      chosen.at = at
      drawing.settle(0.5)
      try assertSeen(drawing)
    }
  }

  private final class Chosen: ObservableObject { @Published var at = 1 }

  private struct ChosenView: View {
    @ObservedObject var model: Chosen
    var body: some View { history(selection: model.at) }
  }

  func testTheWindowHoldsItsLeastSize() {
    let drawing = Drawing(history(run: Samples.run(Samples.ended[2]), selection: 12), size: HistoryView.leastSize)
    XCTAssertEqual(drawing.size, HistoryView.leastSize)
    XCTAssertLessThanOrEqual(drawing.window.contentView!.fittingSize.width, 760)
    XCTAssertLessThanOrEqual(drawing.window.contentView!.fittingSize.height, 560)
  }

  func testOutputIsPlainTextWithNothingToFollow() throws {
    let drawing = Drawing(
      history(run: Samples.run(Samples.ended[0], stdout: Samples.output), selection: 10, part: .output), size: size)
    let view = try XCTUnwrap(drawing.all(NSTextView.self).first)
    XCTAssertEqual(view.string, Shown.visible(Samples.output))
    XCTAssertTrue(view.string.contains("␛[32m") && view.string.contains("⟨U+202E⟩"))
    XCTAssertFalse(
      view.isEditable || view.isRichText || view.isAutomaticLinkDetectionEnabled
        || view.isAutomaticDataDetectionEnabled)
    let storage = try XCTUnwrap(view.textStorage)
    storage.enumerateAttribute(.link, in: NSRange(location: 0, length: storage.length)) { link, _, _ in
      XCTAssertNil(link)
    }
  }

  /// Class: a megabyte of what a run can print, in the forms that are slow to lay out.
  func testAMegabyteIsDrawnAndScrolled() throws {
    let mib = 1 << 20
    let texts = [
      ("lines", Samples.megabyte), ("one line", String(repeating: "x", count: mib)),
      ("newlines", String(repeating: "\n", count: mib)), ("controls", String(repeating: "\u{1b}", count: mib)),
      ("hidden", String(repeating: "\u{202e}", count: mib / 3)),
      ("marks", String(repeating: "e\u{301}\u{301}\u{301}", count: mib / 7)),
      ("wide", String(repeating: "日本語", count: mib / 9)),
    ]
    for (name, text) in texts {
      let run = Samples.run(Samples.ended[0], stdout: text)
      let start = Date()
      let drawing = Drawing(history(run: run, selection: 10, part: .output), size: size)
      _ = drawing.image()
      let drawn = Date()
      let view = try XCTUnwrap(drawing.all(NSTextView.self).first)
      view.scrollToEndOfDocument(nil)
      _ = drawing.image()
      let end = Date()
      print("\(name): drawn in \(drawn.timeIntervalSince(start)) s, at its end in \(end.timeIntervalSince(drawn)) s")
      XCTAssertGreaterThan(view.visibleRect.minY, 1000, name)
      XCTAssertLessThan(end.timeIntervalSince(start), 5, name)
    }
  }

  func testATextGivenAgainKeepsItsPlace() throws {
    let model = Shared()
    let drawing = Drawing(SharedView(model: model), size: size)
    let view = try XCTUnwrap(drawing.all(NSTextView.self).first)
    view.scroll(CGPoint(x: 0, y: 500))
    view.setSelectedRange(NSRange(location: 5, length: 5))
    model.now += 1
    drawing.settle()
    XCTAssertEqual(view.visibleRect.minY, 500)
    XCTAssertEqual(view.selectedRange().length, 5)
    model.text = "another"
    drawing.settle()
    XCTAssertEqual(view.string, "another")
  }

  private final class Shared: ObservableObject {
    @Published var now = 0
    @Published var text = Samples.megabyte
  }

  private struct SharedView: View {
    @ObservedObject var model: Shared
    var body: some View {
      VStack {
        Text(verbatim: "\(model.now)")
        PlainTextView(text: model.text, label: "text")
      }
    }
  }
}
