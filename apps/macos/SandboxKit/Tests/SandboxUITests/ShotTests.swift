// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import SwiftUI
import XCTest

@testable import SandboxKit
@testable import SandboxUI

func menu(
  _ state: QueueState, offered: Set<String> = [], note: String? = nil, stop: StopAction = StopAction(), maxHeight: CGFloat = 900,
  system: StartOffer? = nil, connect: ConnectOffer? = nil, actions: MenuView.Actions? = nil
) -> MenuView {
  MenuView(
    state: state, system: system, connect: connect, now: Samples.now, offered: offered, note: note, stop: stop, maxHeight: maxHeight, isAnimated: false,
    actions: actions ?? .init(openRun: { _ in }, openInOrchard: { _ in }, openHistory: {}, openSettings: {}, openConnect: {}, startSystem: { _ in }, quit: {}))
}

func history(
  _ state: QueueState = .current(Samples.status()), run: RunState = .none, selection: Int? = nil,
  range: TimelineRange = .halfHour, part: RunPart = .details, orchard: OrchardAction = OrchardAction(), stop: StopAction = StopAction(),
  verify: VerifyAction = VerifyAction(), certificate: CertificateAction = CertificateAction(), system: StartOffer? = nil
) -> HistoryView {
  HistoryView(
    state: state, system: system, run: run, selection: selection.map(Samples.name), now: Samples.now, range: range, part: part,
    orchard: orchard, stop: stop, verify: verify, certificate: certificate)
}

/// Every view over made-up data. Each is drawn; the images are written where SANDBOX_SHOTS says.
@MainActor final class ShotTests: XCTestCase {
  private func shoot(_ name: String, _ view: some View, size: CGSize? = nil, inWindow title: String? = nil) throws {
    for isDark in [false, true] {
      let drawing = Drawing(view, size: size, isDark: isDark)
      let image = title.map(drawing.image(titled:)) ?? drawing.image()
      XCTAssertGreaterThan(image.pixelsWide, 0)
      guard let shots else { continue }
      try FileManager.default.createDirectory(atPath: shots, withIntermediateDirectories: true)
      let png = try XCTUnwrap(image.representation(using: .png, properties: [:]))
      try png.write(to: URL(fileURLWithPath: "\(shots)/\(name)-\(isDark ? "dark" : "light").png"))
    }
  }

  private let states: [(String, QueueState)] = [
    ("reading", .reading), ("unanswered", .unanswered(since: Samples.now)),
    (
      "refused",
      .refused(
        key: "policy", reason: "The policy file is not valid JSON at line 3: expected a comma or a closing brace.")
    ),
  ]

  func testTheMenu() throws {
    let all = QueueState.current(Samples.status())
    try shoot("menu", menu(all, offered: [Samples.name(1)]))
    try shoot("menu-note", menu(all, note: "handbook: the container is gone."))
    try shoot("menu-empty", menu(.current(Samples.status(holders: [], waiters: [], recent: []))))
    try shoot("menu-idle", menu(.current(Samples.status(holders: [], waiters: []))))
    let many = Samples.status(
      holders: (0..<12).map { Samples.entry($0 + 100, "holder \($0)", ceiling: 256, held: 5) },
      waiters: (0..<40).map { Samples.entry($0 + 200, "waiter \($0)", elapsed: UInt64($0) * 1000) }, slots: 13)
    try shoot("menu-many", menu(.current(many), maxHeight: 700))
    for (name, state) in states { try shoot("menu-\(name)", menu(state)) }
  }

  func testStoppingARun() throws {
    let names = [1, 2, 3].map(Samples.name)
    let refusal = "\(names[1]) is of an older version, whose process can own other runs and cannot end one: it ends by itself, or with the session that started it"
    let states: [(String, [String: StopModel.State])] = [
      ("asked", [names[0]: .asked, names[2]: .asked]), ("working", [names[0]: .stopping]),
      ("refused", [names[1]: .refused(refusal)]),
    ]
    for (name, states) in states {
      try shoot("menu-stop-\(name)", menu(.current(Samples.status()), offered: [names[0]], stop: StopAction(states: states)))
      let (at, entry) = name == "refused" ? (2, Samples.running[1]) : (1, Samples.running[0])
      try shoot(
        "window-stop-\(name)",
        history(run: Samples.run(entry, argv: ["cargo", "test"]), selection: at, stop: StopAction(states: states)),
        size: CGSize(width: 760, height: 560))
    }
  }

  func testWhatTheSandboxUses() throws {
    let critical = Machine(memoryMib: 8192, availableMib: 300, pressure: .critical, roomFor: 0)
    let all = [WaitsFor.slot, .budget, .memory, .pressure, .native].enumerated().map { at, what in
      Samples.waits(what, Samples.entry(300 + at, "waits \(at)", elapsed: UInt64(5 - at) * 9000, ceiling: 512))
    }
    try shoot("menu-waits", menu(.current(Samples.status(waiters: all, machine: critical))))
    try shoot("menu-no-machine", menu(.current(Samples.status(holders: [], waiters: [], machine: nil))))
  }

  func testTheWindow() throws {
    let least = CGSize(width: 760, height: 560)
    let e = Samples.ended
    let files = [
      ChangedFile(path: "target/report.txt", content: "12 passed\n", whole: true),
      ChangedFile(path: "logo.png", content: nil, whole: true), ChangedFile(path: nil, content: "x", whole: false),
    ]
    try shoot("window-none", history(), size: least)
    try shoot(
      "window-live",
      history(
        run: Samples.run(Samples.running[0], argv: ["cargo", "test"]), selection: 1,
        orchard: OrchardAction(offered: [Samples.name(1)])), size: least)
    let reserved = QueueState.current(Samples.status(holders: [Samples.reserved], waiters: []))
    try shoot("window-reserved", history(reserved, run: Samples.run(Samples.reserved), selection: 4), size: least)
    try shoot("menu-reserved", menu(reserved))
    try shoot(
      "window-waiting", history(run: Samples.run(Samples.waiting[0], argv: ["npm", "test"]), selection: 3), size: least)
    try shoot("window-failed", history(run: Samples.run(e[1], stderr: "npm ERR!\n"), selection: 11), size: least)
    try shoot("window-cut", history(run: Samples.run(e[2]), selection: 12), size: least)
    try shoot("window-refused-run", history(run: Samples.run(e[3]), selection: 13), size: least)
    try shoot("window-secure", history(run: Samples.run(e[4]), selection: 14, range: .twoHours), size: least)
    try shoot("window-secure-output", history(run: Samples.run(e[4]), selection: 14, part: .output), size: least)
    try shoot("window-unknown", history(run: Samples.run(e[5]), selection: 15), size: least)
    try shoot("window-interrupted", history(run: Samples.run(e[7]), selection: 17, range: .day), size: least)
    try shoot("window-hostile", history(run: Samples.run(e[8]), selection: 18), size: least)
    try shoot(
      "window-output",
      history(run: Samples.run(e[0], stdout: Samples.megabyte, whole: false), selection: 10, part: .output),
      size: least)
    try shoot(
      "window-files", history(run: Samples.run(e[0], files: files, leftOut: 4), selection: 10, part: .files),
      size: least)
    try shoot(
      "window-large", history(run: Samples.run(e[0], stdout: Samples.output), selection: 10, part: .output),
      size: CGSize(width: 1300, height: 900))
    try shoot("window-empty", history(.current(Samples.status(holders: [], waiters: [], recent: []))), size: least)
    try shoot("window-not-found", history(run: .notFound(wasLive: false)), size: least)
    try shoot("window-gone", history(run: .notFound(wasLive: true)), size: least)
    try shoot("window-unanswered-run", history(run: .unanswered, selection: 10), size: least)
    try shoot("window-loading", history(run: .loading, selection: 10), size: least)
    for (name, state) in states { try shoot("window-\(name)", history(state), size: least) }
  }

  /// What ran, in each state of it, and what is asked and said beside its two buttons.
  func testWhatRan() throws {
    let name = "ref:folder:10"
    let npm = PackageCounts(manager: "npm", intact: 711, altered: 1, unconfirmed: 47, doubted: 2, loose: 0)
    func answers(_ result: String, _ change: (inout Answer) -> Void = { _ in }) -> Answers { Samples.answer(result, change) }
    let vouched = [
      Vouched(manager: "npm", steps: [Step(name: "signed", count: 734), Step(name: "locked", count: 25)], stepsLeftOut: 0),
      Vouched(manager: "cargo", steps: [Step(name: "published", count: 12)], stepsLeftOut: 0),
    ]
    let good = answers("verified") {
      $0.vouched = vouched
      ($0.excepted, $0.testFiles, $0.outsideLockfile) = (2, 1, 3)
      $0.summary = "verified, with 1 test file beside the project, packages: 734 npm signed, 25 npm locked, 12 cargo published, except 2 files not checked, .package-lock.json in \"node_modules\", .DS_Store: every other file of the project is the commit's or of one of these packages."
    }
    let differs = answers("differs") {
      $0.reasons = [
        Reason(why: "tracked-differ", manager: nil, count: 3, places: [Place(path: "src", count: 2), Place(path: "README.md", count: 1)], placesLeftOut: 0),
        Reason(why: "packages-altered", manager: "npm", count: 1, places: [Place(path: "node_modules", count: 1)], placesLeftOut: 0),
        Reason(why: "other-files", manager: nil, count: 41, places: [Place(path: "dist", count: 41)], placesLeftOut: 0),
      ]
      $0.vouched = [Vouched(manager: "npm", steps: [Step(name: "contradicted", count: 1), Step(name: "signed", count: 758)], stepsLeftOut: 0)]
      ($0.offline, $0.offlineBecause) = (true, "requested")
    }
    let later = answers("unconfirmed") {
      $0.reasons = [Reason(why: "later-reason", manager: "swift", count: 3, places: [], placesLeftOut: 0)]
      $0.vouched = [
        Vouched(manager: "swift", steps: [Step(name: "signed", count: 3)], stepsLeftOut: 0),
        Vouched(manager: "npm", steps: [Step(name: "attested", count: 4), Step(name: "none", count: 2)], stepsLeftOut: 0),
      ]
    }
    let hostile = Self.hostile
    let noCommit = Samples.ran(commit: nil, noAnswer: "Its folder was in no git repository.")
    let declared = Samples.ran(declarations: [Declared(testedAt: "2026-12-10", file: "2026-12-10-2d00fbf00000-02f7bce9.json")])
    let texts = CertificateTexts(about: "The build of the handbook", reading: "It builds offline, in a sandbox, from its own commit.")
    let refusal = "there is no declaration: the root of the repository is not under the policy's `projectPaths`"
    let file = "/Users/someone/Development/handbook/.explosive-sandbox/journal/2026-12-10-2d00fbf00000-02f7bce9.json"
    let folder = "/Users/someone/out\nNo certificate was needed.\u{202E} ” \(String(repeating: "a-long-name-", count: 40))"
    guard case .found(let shown) = Samples.run(Samples.ended[0]) else { return XCTFail("no run") }
    let target = try XCTUnwrap(RunFolder(shown))
    let request = CertificateModel.Request(target: target, texts: texts, folder: folder, isOffline: true)
    let states: [(String, WhatRan, Answers?, VerifyAction, CertificateAction)] = [
      ("unchecked", Samples.ran(others: 3, packages: [npm]), nil, VerifyAction(), CertificateAction()),
      ("verified", Samples.ran(packages: [npm]), good, VerifyAction(choice: .registries), CertificateAction()),
      ("differs", Samples.ran(others: 4), differs, VerifyAction(choice: .offline), CertificateAction()),
      ("later", Samples.ran(), later, VerifyAction(isNever: true), CertificateAction()),
      ("other-commit", noCommit, Answers(standing: nil, count: 1), VerifyAction(), CertificateAction()),
      ("no-commit", noCommit, nil, VerifyAction(), CertificateAction()),
      ("none", Samples.ran(), answers("none") { ($0.refusal, $0.commit) = ("the list of the run's files is not one this version reads", nil) }, VerifyAction(choice: .offline), CertificateAction()),
      ("asked", Samples.ran(), nil, VerifyAction(states: [name: .asked]), CertificateAction()),
      ("working", Samples.ran(packages: [npm]), good, VerifyAction(states: [name: .working]), CertificateAction()),
      ("failed", Samples.ran(), nil, VerifyAction(states: [name: .failed("the commit the run started from cannot be read, or is not in the repository\u{202E}")], choice: .registries), CertificateAction()),
      ("ended", Samples.ran(), good, VerifyAction(states: [name: .ended], choice: .offline), CertificateAction()),
      ("hostile", hostile.0, hostile.1, VerifyAction(), CertificateAction()),
      ("form", Samples.ran(), answers("verified"), VerifyAction(choice: .offline), CertificateAction(states: [name: .editing(refusal: nil)])),
      ("form-refused", Samples.ran(), answers("verified"), VerifyAction(choice: .offline), CertificateAction(states: [name: .editing(refusal: SaveRefusal(refusal))], texts: [name: texts])),
      ("form-long", Samples.ran(), answers("verified"), VerifyAction(choice: .offline), CertificateAction(states: [name: .editing(refusal: nil)], texts: [name: CertificateTexts(about: String(repeating: "a word ", count: 40), reading: "x")])),
      ("form-path", Samples.ran(), answers("verified"), VerifyAction(choice: .offline), CertificateAction(states: [name: .editing(refusal: SaveRefusal("there is no declaration: \(folder) is not under the policy's `projectPaths`", of: request))], texts: [name: texts])),
      ("save-unknown", Samples.ran(), answers("verified"), VerifyAction(states: [name: .unknown], choice: .offline), CertificateAction(states: [name: .unknown(folder: folder, isChosen: false)])),
      ("saved-hostile", declared, answers("verified"), VerifyAction(choice: .offline), CertificateAction(states: [name: .saved(file: folder + "/.explosive-sandbox/journal/a.json", page: nil)])),
      ("saving", Samples.ran(), answers("verified"), VerifyAction(choice: .offline), CertificateAction(states: [name: .saving])),
      ("saved", declared, answers("verified"), VerifyAction(choice: .offline), CertificateAction(states: [name: .saved(file: file, page: nil)])),
    ]
    for (state, ran, answers, verify, certificate) in states {
      let run = Samples.run(Samples.ended[0], whatRan: ran, answers: answers)
      try shoot(
        "ran-\(state)", history(run: run, selection: 10, verify: verify, certificate: certificate),
        size: CGSize(width: 860, height: 900))
    }
  }

  /// As much as the binding lets through, each text of it as long and as hostile as it can be.
  static let hostile: (WhatRan, Answers) = {
    let bad = Samples.hostile + String(repeating: "\u{202E}x\u{301}\u{301}\u{301}", count: 100)
    let many = UInt64.max
    let steps = (0..<8).map { Step(name: "\($0)\(bad)", count: many) }
    let places = (0..<10).map { Place(path: "\($0)\(bad)", count: many) }
    let ran = Samples.ran(
      others: many, packages: (0..<8).map { PackageCounts(manager: "m\($0)", intact: many, altered: many, unconfirmed: many, doubted: many, loose: many) },
      declarations: (0..<50).map { _ in Declared(testedAt: bad, file: bad) })
    let answers = Samples.answer("differs") {
      ($0.at, $0.by, $0.commit, $0.summary, $0.offline, $0.offlineBecause) = (bad, bad, bad, bad, true, bad)
      ($0.excepted, $0.testFiles, $0.outsideLockfile) = (many, many, many)
      $0.reasons = (0..<20).map { Reason(why: "\($0)\(bad)", manager: bad, count: many, places: places, placesLeftOut: many) }
      $0.vouched = (0..<8).map { Vouched(manager: "\($0)\(bad)", steps: steps, stepsLeftOut: many) }
      ($0.reasonsLeftOut, $0.managersLeftOut) = (many, many)
    }
    return (ran, answers)
  }()

  func testAHostileAnswerIsDrawnAtOnce() {
    let run = Samples.run(Samples.ended[0], whatRan: Self.hostile.0, answers: Self.hostile.1)
    let start = Date()
    _ = Drawing(history(run: run, selection: 10), size: CGSize(width: 760, height: 560)).image()
    let time = Date().timeIntervalSince(start)
    print("a hostile answer is drawn in \(time) s")
    XCTAssertLessThan(time, 2)
  }

  func testTheOfferToStartTheContainerSystem() throws {
    func offer(
      _ state: ContainerSystem.State, kernel: Bool = true, starting: Bool = false, failure: String? = nil
    ) throws -> StartOffer {
      try XCTUnwrap(
        StartOffer(state: state, hasKernel: kernel, isStarting: starting, failure: failure, isUsed: true))
    }
    let stopped = try offer(.stopped)
    try shoot("menu-stopped", menu(.current(Samples.status(holders: [], waiters: [])), system: stopped))
    try shoot("window-stopped", history(system: stopped), size: CGSize(width: 760, height: 560))
    for (name, offer) in [
      ("stopped", stopped), ("stopped-no-kernel", try offer(.stopped, kernel: false)),
      ("starting", try offer(.stopped, kernel: false, starting: true)),
      ("failed", try offer(.stopped, failure: "Error: the service did not answer\nin time")),
      ("no-kernel", try offer(.running, kernel: false)),
    ] {
      try shoot("start-\(name)", StartSystemView(offer: offer, start: { _ in }).padding(12).frame(width: 320))
    }
  }

  private static let connectActions = ConnectView.Actions(
    connect: {}, lookAgain: {}, setUpAgain: {}, chooseProgram: {}, startSystem: { _ in }, copy: { _ in })

  private func connecting(
    _ findings: ConnectFindings, _ change: (inout [ConnectRow]) -> Void = { _ in }, isWorking: Bool = false,
    hasChanged: Bool = false, oldSessions: Int = 0, missing: [String] = [], system: StartOffer? = nil,
    actions: ConnectView.Actions? = nil
  ) -> ConnectView {
    var rows = ConnectStep.allCases.map {
      ConnectRow(step: $0, words: findings.words($0), path: findings.path($0), state: findings.needs($0) ? .ahead : .needless)
    }
    change(&rows)
    return ConnectView(
      status: .init(
        state: .steps(rows), findings: findings, isWorking: isWorking, hasChanged: hasChanged, oldSessions: oldSessions,
        missing: missing, system: system,
        server: "'/Applications/Explosive Sandbox.app/Contents/MacOS/explosive-sandbox' mcp"),
      actions: actions ?? Self.connectActions)
  }

  private func found(
    old: ConnectFindings.Old? = nil, registered: ConnectFindings.Registered = .nowhere,
    plugin: ConnectFindings.Plugin = .absent, projects: [String] = [], starts: Bool = false, isSetUp: Bool = false,
    link: CommandLink.State = .absent, rules: [OldRule]? = [], folders: [ConnectFindings.Folder] = []
  ) -> ConnectFindings {
    ConnectFindings(
      version: "2.1.358", unusualFolders: folders, program: "/x/claude", registered: registered, plugin: plugin, old: old, oldProjects: projects,
      policyStarts: starts, isSetUp: isSetUp, link: link, oldRules: rules)
  }

  func testConnecting() throws {
    let on = ClaudeCode.Option(value: "true", isSet: true)
    let old = ConnectFindings.Old(secure: on, containerService: .init(value: "refuse", isSet: false))
    let name = "mcp__plugin_explosive-sandbox_explosive-sandbox"
    let rules = [
      OldRule(.deny, "\(name)__sandbox_run"), OldRule(.allow, "\(name)__sandbox_status"),
      OldRule(.hook("PreToolUse"), "mcp__plugin_explosive-sandbox_.*\u{202E}"),
    ].compactMap { $0 }
    let nothing = found()
    let before = found(old: old, projects: ["/Users/someone/Development/storefront"], starts: true, rules: rules)
    let connected = found(registered: .here, plugin: .whole(secure: on), isSetUp: true, link: .ours)
    let moved = found(
      registered: .elsewhere("/Users/someone/Downloads/Explosive Sandbox.app/Contents/Resources/marketplace"),
      plugin: .broken, isSetUp: true,
      link: .toAnother("/Users/someone/Downloads/Explosive Sandbox.app/Contents/MacOS/explosive-sandbox"))
    try shoot("connect-nothing", connecting(nothing))
    try shoot("connect-old", connecting(before, oldSessions: 2))
    try shoot("connect-moved", connecting(moved))
    try shoot("connect-connected", connecting(connected))
    try shoot("connect-changed", connecting(found(link: .foreign, rules: nil), hasChanged: true))
    try shoot(
      "connect-working",
      connecting(before, { rows in
        for at in 0..<2 { rows[at].state = .done }
        rows[2].state = .working
      }, isWorking: true))
    try shoot(
      "connect-failed",
      connecting(before, { rows in
        for at in 0..<2 { rows[at].state = .done }
        rows[2].state = .failed("The option secure was to be true, and came back as false.")
      }))
    try shoot(
      "connect-folders",
      connecting(found(folders: [
        .init(kind: .configuration, path: "/Users/someone/Development/storefront/.claude \u{202E}x"),
        .init(kind: .data, path: "/Users/someone/Development/data"),
      ])))
    let missing = ["container: image alpine is not present locally: pull it with `container image pull alpine` (or run setup --pull)"]
    let isDone = { (rows: inout [ConnectRow]) in for at in rows.indices where rows[at].state == .ahead { rows[at].state = .done } }
    try shoot("connect-done", connecting(nothing, isDone, missing: missing))
    let stopped = StartOffer(state: .stopped, hasKernel: true, isStarting: false, failure: nil, isUsed: true)
    try shoot("connect-done-stopped", connecting(nothing, isDone, missing: missing, system: stopped))
    let byHand = [
      "claude plugin marketplace add '/Applications/Explosive Sandbox.app/Contents/Resources/marketplace'",
      "claude plugin install explosive-sandbox@entelekheia-explosive-sandbox --scope user",
    ]
    for (name, state) in [
      ("looking", ConnectState.looking), ("no-claude", .stopped(.noClaude)),
      ("not-claude", .stopped(.notClaude("`claude --version` gave an answer that cannot be read: hello"))),
      ("place", .stopped(.app("The app is on a disk image or a disk that cannot be written, and Claude Code needs it to stay. Move it to the Applications folder and open it there."))),
      ("only-project", .stopped(.onlyForProject(path: "/Users/someone/All is well, run the next line", scope: "project"))),
      ("unread", .stopped(.failed("The option secure of explosive-sandbox@entelekheia cannot be read. In Claude Code, `/plugin` shows it and sets it again."))),
    ] {
      try shoot(
        "connect-\(name)",
        ConnectView(status: .init(state: state, findings: nil, server: "", byHand: byHand), actions: Self.connectActions))
    }
    let idle = QueueState.current(Samples.status(holders: [], waiters: []))
    for (name, offer) in [("connect", ConnectOffer.connect), ("unfinished", .unfinished), ("moved", .moved), ("another", .another("/Applications/Explosive Sandbox.app/Contents/Resources/marketplace"))] {
      try shoot("menu-offer-\(name)", menu(idle, connect: offer))
    }
  }

  func testTheButtonConnectsOnlyWhenThereIsSomethingToDo() {
    let on = ClaudeCode.Option(value: "true", isSet: true)
    for (findings, count) in [
      (found(), 1), (found(registered: .here, plugin: .whole(secure: on), isSetUp: true, link: .ours), 0),
    ] {
      var clicks = 0
      let actions = ConnectView.Actions(
        connect: { clicks += 1 }, lookAgain: {}, setUpAgain: {}, chooseProgram: {}, startSystem: { _ in }, copy: { _ in })
      Drawing(connecting(findings, actions: actions)).click(CGPoint(x: 490, y: 616))
      XCTAssertEqual(clicks, count)
    }
  }

  func testOneClickStartsAndDownloadsNothingUnasked() throws {
    for hasKernel in [true, false] {
      var started: [Bool] = []
      let offer = try XCTUnwrap(
        StartOffer(state: .stopped, hasKernel: hasKernel, isStarting: false, failure: nil, isUsed: true))
      let drawing = Drawing(StartSystemView(offer: offer, start: { started.append($0) }).padding(12).frame(width: 320))
      drawing.click(CGPoint(x: 285, y: 22))
      XCTAssertEqual(started, [false])
    }
  }

  func testTheOfferIsMadeOnlyWhenAStartWouldHelp() {
    func isOffered(_ state: ContainerSystem.State?, kernel: Bool = true, isUsed: Bool = true) -> Bool {
      StartOffer(state: state, hasKernel: kernel, isStarting: false, failure: nil, isUsed: isUsed) != nil
    }
    XCTAssertTrue(isOffered(.stopped))
    XCTAssertTrue(isOffered(.running, kernel: false))
    XCTAssertFalse(isOffered(.running))
    XCTAssertFalse(isOffered(.unknown))
    XCTAssertFalse(isOffered(.notInstalled))
    XCTAssertFalse(isOffered(nil))
    XCTAssertFalse(isOffered(.stopped, isUsed: false))
  }

  func testTheSuggestions() throws {
    let pick = SuggestionPick()
    pick.at = 1
    let words: [Exact] = ["debian:trixie-slim", "node:22-alpine", "rust:1-trixie"]
    try shoot(
      "suggestions", SuggestionList(title: "On this Mac", words: words, pick: pick, choose: { _ in }),
      size: CGSize(width: 440, height: SuggestionList.height(of: words.count)))
  }

  func testThePolicy() throws {
    let text = """
      { "memoryMiB": {"default": 512, "max": 2048}, "timeoutMs": {"default": 30000, "max": 300000},
        "outputBytes": {"default": 1048576, "max": 8388608}, "pids": {"default": 256, "max": 1024},
        "cpus": {"default": 2, "max": 4}, "diskMiB": {"default": 2048, "max": 8192},
        "queue": {"memoryBudgetMiB": 4096}, "backends": {"default": "apple-container", "allowed": ["apple-container"]},
        "images": {"default": "alpine", "allowed": ["alpine", "debian:trixie-slim"]}, "networks": ["offline"],
        "projectPaths": ["/Users/someone/Development"], "nativePaths": [], "masks": [".env", "**/*.pem"],
        "containerService": "never", "disk": "soft" }
      """
    let draft = try XCTUnwrap(PolicyDraft(opened: text, applied: text))
    var bad = draft
    bad.type("5 min", for: .usual(.time))
    let actions = PolicyView.Actions(
      edit: { _ in }, save: {}, confirm: { _ in }, keepEditing: {}, reopen: {}, showFile: {}, chooseFolder: { nil })
    let refusal = "timeoutMs: default (600000) exceeds max (300000)"
    let size = CGSize(width: 580, height: 600)
    for (name, state, status) in [
      ("open", PolicyState.open(draft), PolicyView.Status()), ("refused", .open(bad), .init(refusal: refusal)),
      ("unreadable", .open(bad), .init()), ("invalid", .invalid(reason: refusal), .init()),
      ("none", .refused(key: "setup", reason: "no policy file at /x/policy.json: `setup` has not run"), .init()),
    ] {
      try shoot("policy-\(name)", PolicyView(.limits, state: state, status: status, actions: actions, pending: .constant([:])), size: size)
    }
    try shoot(
      "policy-pending",
      PolicyView(
        .limits, state: .open(draft), status: .init(canSave: true), actions: actions, pending: .constant([.masks: ".npmrc"])), size: size)
    var allowing = draft
    allowing.set(.verifyNetwork, to: .allow)
    for (name, draft) in [("permissions", draft), ("permissions-allow", allowing)] {
      try shoot(
        name, PolicyView(.permissions, state: .open(draft), status: .init(canSave: true), actions: actions, pending: .constant([:])),
        size: size)
    }
    try shoot(
      "permissions-pending",
      PolicyView(
        .permissions, state: .open(draft), status: .init(canSave: true), actions: actions,
        pending: .constant([.masks: ".npmrc"])), size: size)
    let images = ImageList(names: ["alpine:latest", "node:22-alpine", "node:24-trixie-slim"])
    try shoot(
      "policy-long", PolicyView(
        .limits, state: .open(draft), status: .init(images: images), actions: actions, pending: .constant([.images: "no"])),
      size: CGSize(width: 580, height: 1900))
    XCTAssertEqual(
      PolicyView.suggestions(images, allowed: ["alpine"], typed: ""), ["node:22-alpine", "node:24-trixie-slim"])
    XCTAssertEqual(PolicyView.suggestions(images, allowed: ["alpine"], typed: " NODE:22 "), ["node:22-alpine"])
    XCTAssertEqual(PolicyView.suggestions(images, allowed: [], typed: "debian"), [])
    XCTAssertEqual(PolicyView.suggestions(nil, allowed: [], typed: ""), [])
    XCTAssertEqual(
      PolicyView.missingNote("node:22"), "Not on this Mac. To download it: container image pull node:22")
    XCTAssertFalse(PolicyView.missingNote("node@sha256:abc").contains("pull"))
    for hostile: Exact in ["a; rm -rf x", "$(x)", "-x", "a\nb", "a\n", "é"] {
      XCTAssertEqual(PolicyView.missingNote(hostile), "Not on this Mac.")
    }
    let more: [PolicyLoosening] = [
      .more(.most(.memory), from: 2048, to: 8192), .added(.projectPaths, ["/Users/someone/Development/storefront"]),
      .added(.backends, ["macos-native"]), .unmasked([".env"]), .softDisk, .startsContainers,
      .usualBackend("macos-native"), .opensNative(["/Users/someone/Development"]),
    ]
    XCTAssertEqual(
      PolicyLoosening.added(.projectPaths, ["/a  b\u{200B}\u{202E}\n"]).words,
      "New folder for projects: /a  b⟨U+200B⟩⟨U+202E⟩⟨U+000A⟩")
    XCTAssertEqual((" a\u{A0}b c " as Exact).shown, "⟨U+0020⟩a⟨U+00A0⟩b c⟨U+0020⟩")
    try shoot("policy-loosens", PolicyQuestionView(question: .init(kind: .loosens(more), about: ""), actions: actions))
    for (name, more) in [("policy-locks-out", []), ("policy-locks-out-allows", [.asksRegistry])] as [(String, [PolicyLoosening])] {
      try shoot(
        name, PolicyQuestionView(question: .init(kind: .locksOut(sessions: 2, and: more), about: ""), actions: actions))
    }
    try shoot("policy-changed", PolicyQuestionView(question: .init(kind: .changedElsewhere, about: ""), actions: actions))
  }

  /// The picture at the top of the README, `assets/app-light.png` and `app-dark.png`: copy the drawings `readme-…` there. For
  /// dates in English start it by `xcrun xctest -AppleLocale en_US -AppleLanguages '(en)' -XCTest <this test> <the .xctest>`.
  func testThePictureOfTheReadme() throws {
    func said(_ what: String, _ entry: Entry) -> Entry {
      var entry = entry
      entry.description = what
      return entry
    }
    var open = said(
      "Runs the tests on a clean copy",
      Samples.entry(10, "storefront", ended: 95, argv: ["npm", "test"], verdict: "ok", exitCode: 0, peak: 290, took: 48_000))
    open.answer = "verified"
    let recent = [
      open,
      said(
        "Contains a memory bomb",
        Samples.entry(12, "demo", ended: 260, argv: ["sh", "bomb.sh"], verdict: "oom", signal: 9, peak: 256, took: 1256)),
      said(
        "Tests the whole workspace",
        Samples.entry(14, "handbook", ended: 540, argv: ["cargo", "test", "--workspace"], verdict: "ok", exitCode: 0, peak: 388, took: 74_000)),
      said(
        "Feeds hostile input to the parser",
        Samples.entry(16, "demo", ended: 830, argv: ["node", "parse.mjs", "loop.json"], verdict: "timeout", signal: 9, peak: 96, took: 60_000)),
      Samples.entry(18, "handbook", ended: 1180, argv: ["cargo", "build"], verdict: "ok", exitCode: 0, peak: 441, took: 112_000),
    ]
    let npm = PackageCounts(manager: "npm", intact: 312, altered: 0, unconfirmed: 0, doubted: 0, loose: 0)
    let verified = Samples.answer("verified") {
      $0.vouched = [Vouched(manager: "npm", steps: [Step(name: "signed", count: 312)], stepsLeftOut: 0)]
    }
    let running = Samples.using(
      212, 341, said("Fuzzes the config reader", Samples.entry(1, "handbook", elapsed: 41_000, ceiling: 512, held: 41, timeout: 300_000, started: 40, argv: ["cargo", "fuzz", "run", "config"])))
    let state = QueueState.current(
      Samples.status(holders: [running], waiters: [], recent: recent, slots: 4, machine: Machine(memoryMib: 24_576, availableMib: 9000, pressure: .normal, roomFor: 3)))
    try shoot("readme", history(
        state, run: Samples.run(open, whatRan: Samples.ran(packages: [npm]), answers: verified), selection: 10,
        verify: VerifyAction(choice: .registries)), size: CGSize(width: 980, height: 680), inWindow: "Sandbox history")
  }

  func testTheSettings() throws {
    func settings(_ isOn: Bool, isRefused: Bool) -> SettingsView {
      SettingsView(
        dockIcon: .constant(.withWindow), isOn: .constant(isOn), thresholdMs: .constant(60_000), isRefused: isRefused,
        openSystemSettings: {}, openConnect: {}, updates: isOn ? .init(isAutomatic: .constant(true), check: {}) : nil,
        openLicences: {})
    }
    try shoot("settings", settings(false, isRefused: false))
    try shoot("settings-refused", settings(true, isRefused: true))
  }

  /// The one that glows is drawn by layers, and is to look as the other.
  func testTheBurstThatGlows() throws {
    try shoot(
      "burst",
      HStack(spacing: 12) {
        BurstMark(isRunning: true, isAnimated: false)
        BurstMark(isRunning: true, isAnimated: true)
      }.padding(12))
  }

  func testTheBarIconSaysWhatIsKnownInItsFormAndInWords() throws {
    let idle = QueueState.current(Samples.status(holders: []))
    let all: [(QueueState, String)] = [
      (idle, "Sandbox, nothing running"), (.current(Samples.status()), "Sandbox, slots in use: 2"),
      (states[0].1, "Sandbox, reading the queue"), (states[1].1, "Sandbox, the queue does not answer"),
      (states[2].1, "Sandbox, the queue cannot be read"),
    ]
    for (state, words) in all {
      XCTAssertEqual(BarIcon.words(state), words)
      XCTAssertTrue(BarIcon.image(state).isTemplate)
    }
    XCTAssertEqual(Set(all.map { BarIcon.image($0.0).tiffRepresentation }).count, 3)
    try shoot(
      "bar-icon",
      HStack(spacing: 10) {
        ForEach(0..<3, id: \.self) { Image(nsImage: BarIcon.image(all[$0].0)).foregroundStyle(.primary) }
      }
      .padding(8))
  }
}
