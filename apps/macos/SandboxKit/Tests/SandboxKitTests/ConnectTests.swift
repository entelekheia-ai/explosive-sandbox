// SPDX-License-Identifier: Apache-2.0
import XCTest

@testable import SandboxKit

@MainActor final class ConnectTests: XCTestCase {
  private let add = "claude plugin marketplace add APP/Contents/Resources/marketplace --json"
  private let install = "claude plugin install \(ClaudeCode.plugin) --scope user --json"
  private let installSecure = "claude plugin install \(ClaudeCode.plugin) --scope user --config secure=true --json"
  private let uninstall = "claude plugin uninstall \(ClaudeCode.oldPlugin) --scope user --json"
  private let setup = "app --data DATA setup"

  private func states(_ model: ConnectModel) -> [ConnectRow.State] {
    if case .steps(let rows) = model.state { return rows.map(\.state) } else { return [] }
  }

  private func failure(_ model: ConnectModel) -> String {
    for case .failed(let reason) in states(model) { return reason }
    if case .stopped(.failed(let reason)) = model.state { return reason }
    return ""
  }

  func testAMacWithNothingIsLookedAtAndThenConnected() async throws {
    let mac = try MadeUpMac()
    let model = mac.model()
    await model.look()
    XCTAssertEqual(states(model), [.ahead, .needless, .ahead, .needless, .ahead, .ahead])
    XCTAssertEqual(mac.changes, [], "nothing is done before the click")
    XCTAssertNil(FileManager.default.contents(atPath: mac.link))
    await model.connect()
    XCTAssertEqual(states(model), [.done, .needless, .done, .needless, .done, .done])
    XCTAssertEqual(mac.changes, [add, install, setup])
    XCTAssertEqual(try FileManager.default.destinationOfSymbolicLink(atPath: mac.link), mac.app.command)
    XCTAssertEqual(model.missing, ["container: the container system is not running"])
    XCTAssertEqual(model.server, "\(mac.link) mcp")
    let once = mac.changes.count
    await model.setUpAgain()
    XCTAssertEqual(mac.changes.count, once + 1, "what is missing is asked for again")
    XCTAssertTrue(model.isConnected)

    // The next time there is nothing to do, and a click does nothing.
    try mac.forgetLog()
    let again = mac.model()
    await again.look()
    XCTAssertEqual(states(again), Array(repeating: .needless, count: 6))
    XCTAssertFalse(again.canConnect)
    await again.connect()
    XCTAssertEqual(mac.changes, [])
  }

  func testTheOptionsOfTheOldPluginAreKept() async throws {
    let mac = try MadeUpMac()
    try mac.installOld(["secure": "true", "container_service": "refuse"])
    try mac.setPolicy(starts: true)
    let before = try String(contentsOfFile: "\(mac.data.path)/policy.json", encoding: .utf8)
    let model = mac.model()
    await model.look()
    XCTAssertFalse(states(model).contains(.needless))
    await model.connect()
    XCTAssertEqual(states(model), Array(repeating: .done, count: 6), failure(model))
    XCTAssertEqual(mac.changes, [add, installSecure, uninstall, setup])
    XCTAssertEqual(mac.option("secure", of: ClaudeCode.plugin), "true")
    XCTAssertTrue(mac.has("other-plugin@entelekheia"))
    XCTAssertEqual(mac.read("claude/m/entelekheia"), "/x/old")
    // One word of the policy changed, and no key came to it.
    let after = try XCTUnwrap(JSON(text: String(contentsOfFile: "\(mac.data.path)/policy.json", encoding: .utf8)))
    var expected = try XCTUnwrap(JSON(text: before))
    expected[["containerService"]] = .string("refuse")
    XCTAssertEqual(after, expected)
  }

  func testThePolicyChangesOnlyWhenTheOldPluginIsStricter() async throws {
    for (option, starts, changes) in [
      ("start", true, false), ("refuse", false, false), (nil, false, false), ("start", false, false),
      // Not set, it refused: both had to say `start`.
      (nil, true, true),
    ] {
      let mac = try MadeUpMac()
      try mac.installOld(option.map { ["container_service": $0] } ?? [:])
      try mac.setPolicy(starts: starts)
      let before = try String(contentsOfFile: "\(mac.data.path)/policy.json", encoding: .utf8)
      let model = mac.model()
      await model.look()
      await model.connect()
      XCTAssertTrue(model.isConnected, failure(model))
      XCTAssertFalse(mac.has(ClaudeCode.oldPlugin))
      let after = try String(contentsOfFile: "\(mac.data.path)/policy.json", encoding: .utf8)
      XCTAssertEqual(after != before, changes, "\(option ?? "not set") \(starts)")
    }
  }

  /// Class: the old plugin goes, and with it an option that is not in the new one.
  func testTheOldPluginStaysWhenItsOptionsAreNotCertain() async throws {
    let old = ["secure": "true", "container_service": "start"]
    for (what, options, fault, words) in [
      ("a value that is not taken", ["secure": "yes"], nil, "secure"),
      ("an option it does not declare", old, "undeclared", "secure"),
      ("it comes back other", old, "other-value", "came back as false"),
      ("it is not taken by the new one", old, "not-applied", "without its options"),
      ("the marketplace is not added", old, "add", "no such marketplace"),
      ("a list that cannot be read", old, "list", "cannot be read"),
    ] as [(String, [String: String], String?, String)] {
      let mac = try MadeUpMac()
      try mac.installOld(options)
      if let fault { try mac.fault(fault, "Welcome!") }
      let model = mac.model()
      await model.look()
      await model.connect()
      XCTAssertTrue(failure(model).contains(words), "\(what): \(failure(model))")
      XCTAssertTrue(mac.has(ClaudeCode.oldPlugin), what)
      XCTAssertEqual(mac.option("secure", of: ClaudeCode.oldPlugin), options["secure"], what)
      XCTAssertFalse(mac.changes.contains(uninstall), what)
      XCTAssertFalse(mac.changes.contains(setup), "what follows a failure is not done: \(what)")
      XCTAssertFalse(model.isConnected)
      XCTAssertFalse(mac.has(ClaudeCode.plugin), "a plugin that would write what secure keeps out is active: \(what)")
      guard fault != nil else { continue }

      // Doing it again goes on from there.
      try mac.mend()
      await model.look()
      await model.connect()
      XCTAssertTrue(model.isConnected, "\(what): \(failure(model))")
      XCTAssertEqual(mac.option("secure", of: ClaudeCode.plugin), "true", what)
      XCTAssertFalse(mac.has(ClaudeCode.oldPlugin), what)
    }
  }

  /// Class: what a failed step leaves writes what was asked to be kept out, and nobody is told.
  func testAPluginThatCannotBeTakenOutAgainIsSaidToBeActive() async throws {
    for fault in ["not-applied", "other-value"] {
      let mac = try MadeUpMac()
      try mac.installOld(["secure": "true"])
      try mac.fault(fault)
      try mac.fault("uninstall")
      let model = mac.model()
      await model.look()
      await model.connect()
      XCTAssertTrue(mac.has(ClaudeCode.plugin))
      XCTAssertTrue(failure(model).contains("active, with secure off"), failure(model))
    }
  }

  func testAPluginThatWasThereGetsItsSecureBack() async throws {
    for (fault, secure, isOn, words) in [
      ("other-once", "true", true, "secure is on, as before"), ("other-value", "true", true, "secure is off, and was on"),
      ("not-applied", "false", true, "secure is off, as before"), ("other-once", "true", false, "turned off, as before"),
    ] {
      let mac = try MadeUpMac()
      try mac.installOld(["secure": "true"])
      // It was connected with another copy of the app.
      try mac.write("copy/explosive-sandbox/plugin", "")
      try mac.write("claude/m/\(ClaudeCode.marketplace)", "\(mac.root)/copy")
      try mac.write("claude/p/\(ClaudeCode.plugin)", "user")
      try mac.write("claude/o/\(ClaudeCode.plugin)/secure", secure)
      if !isOn { try mac.fault("disabled-\(ClaudeCode.plugin)") }
      try mac.fault(fault)
      let model = mac.model()
      await model.look()
      await model.connect()
      XCTAssertFalse(model.isConnected)
      XCTAssertTrue(failure(model).contains(words), "\(fault): \(failure(model))")
      XCTAssertEqual(mac.option("secure", of: ClaudeCode.plugin), fault == "other-value" ? "false" : secure, fault)
      XCTAssertEqual(mac.read("claude/f/disabled-\(ClaudeCode.plugin)") == nil, isOn)
      XCTAssertTrue(mac.has(ClaudeCode.plugin) && mac.has(ClaudeCode.oldPlugin), fault)
    }
  }

  func testAnAnswerThatDoesNotSayWhereItLoadsFromIsNotThisApp() async throws {
    let mac = try MadeUpMac()
    try mac.fault("no-folder")
    let model = mac.model()
    await model.look()
    await model.connect()
    XCTAssertTrue(failure(model).contains("does not load"), failure(model))
    XCTAssertFalse(mac.has(ClaudeCode.plugin))
  }

  /// Class: a connect that was not done to its end, and that nothing speaks of again.
  func testAConnectThatWasNotFinishedIsOfferedAgain() async throws {
    let mac = try MadeUpMac()
    try mac.installOld(["secure": "true"])
    try mac.fault("setup")
    let first = mac.model()
    first.wasOpened()
    await first.look()
    await first.connect()
    XCTAssertEqual(first.offer, .unfinished)
    try mac.forgetLog()
    let next = mac.model()
    await next.start()
    XCTAssertEqual(next.offer, .unfinished)
    XCTAssertEqual(mac.read("claude/log"), "", "it takes no program to know it")
    try mac.mend()
    await next.look()
    await next.connect()
    XCTAssertTrue(next.isConnected, failure(next))
    XCTAssertNil(next.offer)
    let last = mac.model()
    await last.start()
    XCTAssertNil(last.offer)
  }

  /// It ends after its first step, as when the app quits then.
  func testOneThatEndedInTheMiddleIsOfferedAgain() async throws {
    let mac = try MadeUpMac()
    try mac.installOld(["secure": "true"])
    try mac.fault("wait-install")
    let first = mac.model()
    first.wasOpened()
    await first.look()
    let connecting = Task { await first.connect() }
    await within(5, for: "the second step") { self.states(first)[2] == .working }
    let next = mac.model()
    await next.start()
    XCTAssertEqual(next.offer, .unfinished)
    try mac.mend()
    await connecting.value
  }

  /// Class: what started the app decides what a program it starts loads, or where that one writes.
  func testTheProgramsGetOnlyTheVariablesTheyNeed() async throws {
    let bad = ["NODE_OPTIONS", "BUN_OPTIONS", "BASH_ENV", "CLAUDE_CONFIG_DIR", "EXPLOSIVE_SANDBOX_DATA", "GIT_CONFIG_GLOBAL", "ES_TEST"]
    let good = [
      "HTTPS_PROXY", "no_proxy", "NODE_EXTRA_CA_CERTS", "SSL_CERT_FILE", "EXPLOSIVE_SANDBOX_SECURE", "EXPLOSIVE_SANDBOX_PLUGIN_SECURE",
      "EXPLOSIVE_SANDBOX_CONTAINER_SERVICE",
    ]
    let before = ProcessInfo.processInfo.environment
    for name in bad + good { setenv(name, "/from-outside", 1) }
    defer {
      for name in bad + good { if let old = before[name] { setenv(name, old, 1) } else { unsetenv(name) } }
    }
    let mac = try MadeUpMac()
    try mac.fault("say-variables")
    let model = mac.model()
    await model.look()
    await model.connect()
    XCTAssertTrue(model.isConnected, failure(model))
    for who in ["claude", "app"] {
      let said = try XCTUnwrap(mac.read("claude/variables-\(who)"), who)
      let names = Set(said.split(separator: "\n").filter { $0.hasSuffix("/from-outside") }.map { $0.prefix { $0 != "=" } }.map(String.init))
      XCTAssertEqual(names, Set(good), who)
      XCTAssertTrue(said.contains("HOME=\(mac.home)\n"), who)
    }
  }

  func testFoldersThatAreNotTheUsualOnesAreShownBefore() async throws {
    let mac = try MadeUpMac()
    let model = mac.model()
    await model.look()
    // A test has no usual data folder.
    XCTAssertEqual(model.findings?.unusualFolders, [.init(kind: .data, path: mac.data.path)])
    mac.configuration = "\(mac.root)/other"
    let other = mac.model()
    await other.look()
    XCTAssertEqual(
      other.findings?.unusualFolders,
      [.init(kind: .configuration, path: "\(mac.root)/other"), .init(kind: .data, path: mac.data.path)])
    XCTAssertEqual(ConnectFindings.unusual(home: "/h", configuration: "/h/.claude", dataDir: "/h/Library/Application Support/explosive-sandbox"), [])
    mac.configuration = "relative"
    let relative = mac.model()
    await relative.look()
    XCTAssertTrue(failure(relative).contains("CLAUDE_CONFIG_DIR"), failure(relative))
    // Nor is it asked at a start, where a move is looked for.
    mac.preferences.set("/x/before" as Any, forKey: "connectedMarketplace")
    try mac.forgetLog()
    await mac.model().start()
    XCTAssertEqual(mac.read("claude/log"), "")
  }

  func testAPolicyThatCannotBeReadKeepsTheOldPlugin() async throws {
    let mac = try MadeUpMac()
    try mac.installOld([:])
    try Data("{ not".utf8).write(to: URL(fileURLWithPath: "\(mac.data.path)/policy.json"))
    let model = mac.model()
    await model.look()
    XCTAssertTrue(failure(model).contains("policy"))
    XCTAssertEqual(mac.changes, [])
  }

  /// The new plugin may have been set by hand since a first try. The stricter of the two stays.
  func testSecureIsNeverTurnedOff() async throws {
    for (old, mine) in [("false", "true"), ("true", "false")] {
      let mac = try MadeUpMac()
      try mac.installOld(["secure": old])
      try mac.write("claude/m/\(ClaudeCode.marketplace)", mac.app.marketplace)
      try mac.write("claude/p/\(ClaudeCode.plugin)", "user")
      try mac.write("claude/o/\(ClaudeCode.plugin)/secure", mine)
      let model = mac.model()
      await model.look()
      await model.connect()
      XCTAssertTrue(model.isConnected, failure(model))
      XCTAssertEqual(mac.option("secure", of: ClaudeCode.plugin), "true")
    }
  }

  func testAnOldPluginOfAProjectIsNamedAndLeft() async throws {
    let mac = try MadeUpMac()
    try mac.installOld(["secure": "true"], scope: "project")
    let model = mac.model()
    await model.look()
    XCTAssertEqual(model.state, .stopped(.onlyForProject(path: "/x/project", scope: "project")), "its options cannot be read from here")
    XCTAssertFalse(model.canConnect)
    // With the app's plugin there already, it only stays.
    try mac.write("claude/m/\(ClaudeCode.marketplace)", mac.app.marketplace)
    try mac.write("claude/p/\(ClaudeCode.plugin)", "user")
    await model.look()
    await model.connect()
    XCTAssertTrue(model.isConnected, failure(model))
    XCTAssertEqual(model.findings?.oldProjects, ["/x/project"])
    XCTAssertTrue(mac.has(ClaudeCode.oldPlugin))
  }

  func testAMovedAppIsFoundAtItsStartAndRepaired() async throws {
    let mac = try MadeUpMac()
    try mac.installOld(["secure": "true"])
    let first = mac.model()
    await first.start()
    XCTAssertEqual(first.offer, .connect)
    await first.look()
    await first.connect()
    XCTAssertNil(first.offer)
    try mac.forgetLog()
    let same = mac.model()
    await same.start()
    XCTAssertEqual(mac.read("claude/log"), "", "an ordinary start runs nothing")
    XCTAssertNil(same.offer)

    try mac.moveApp()
    let moved = mac.model()
    await moved.start()
    XCTAssertEqual(moved.offer, .moved)
    XCTAssertEqual(mac.changes, [], "nothing is repaired unasked")
    await moved.look()
    XCTAssertEqual(states(moved), [.ahead, .needless, .ahead, .needless, .needless, .ahead])
    await moved.connect()
    XCTAssertTrue(moved.isConnected, failure(moved))
    XCTAssertNil(moved.offer)
    XCTAssertEqual(mac.option("secure", of: ClaudeCode.plugin), "true")
    XCTAssertEqual(try FileManager.default.destinationOfSymbolicLink(atPath: mac.link), mac.app.command)
  }

  /// Class: said to be connected, and the plugin does not load from this app.
  func testAPluginThatIsTurnedOffWithAnotherCopyIsTurnedOnHere() async throws {
    let mac = try MadeUpMac()
    try mac.write("copy/explosive-sandbox/plugin", "")
    try mac.write("claude/m/\(ClaudeCode.marketplace)", "\(mac.root)/copy")
    try mac.write("claude/p/\(ClaudeCode.plugin)", "user")
    try mac.write("claude/o/\(ClaudeCode.plugin)/secure", "true")
    try mac.fault("disabled-\(ClaudeCode.plugin)")
    let model = mac.model()
    await model.look()
    await model.connect()
    XCTAssertTrue(model.isConnected, failure(model))
    XCTAssertNil(mac.read("claude/f/disabled-\(ClaudeCode.plugin)"))
    XCTAssertEqual(mac.option("secure", of: ClaudeCode.plugin), "true")
  }

  func testAMoveIsSeenAfterAConnectThatWasNotFinished() async throws {
    let mac = try MadeUpMac()
    try mac.fault("setup")
    let first = mac.model()
    await first.look()
    await first.connect()
    XCTAssertFalse(first.isConnected)
    try mac.moveApp()
    let moved = mac.model()
    await moved.start()
    XCTAssertEqual(moved.offer, .moved)
  }

  func testWhatIsRegisteredDecidesWhatAStartOffers() async throws {
    let mac = try MadeUpMac()
    let kept = "connectedMarketplace"
    mac.preferences.set("/x/before" as Any, forKey: kept)
    // Another copy of the app that is still there.
    try mac.write("copy/x", "")
    try mac.write("claude/m/\(ClaudeCode.marketplace)", "\(mac.root)/copy")
    let model = mac.model()
    await model.start()
    XCTAssertEqual(model.offer, .another("\(mac.root)/copy"))
    // No answer changes nothing.
    try mac.fault("version", "x")
    try FileManager.default.removeItem(atPath: "\(mac.root)/claude/m/\(ClaudeCode.marketplace)")
    let gone = mac.model()
    await gone.start()
    XCTAssertNil(gone.offer)
    XCTAssertNil(mac.preferences.object(forKey: kept), "the user took it out")
  }

  func testNothingIsOfferedOrDoneFromAPlaceThatWillGo() async throws {
    let mac = try MadeUpMac()
    mac.refusal = "Move it."
    let model = mac.model()
    await model.look()
    XCTAssertEqual(model.state, .stopped(.app("Move it.")))
    await model.connect()
    XCTAssertNil(mac.read("claude/log"))
    let there = AppPlace(bundle: "/private/var/folders/x/AppTranslocation/1/d/Explosive Sandbox.app")
    XCTAssertNotNil(there.willGo())
    XCTAssertNotNil(AppPlace(bundle: "/System/Applications/Calculator.app").willGo(), "it is on a volume that is read only")
    XCTAssertNotNil(AppPlace(bundle: "\(mac.root)/none").willGo())
    XCTAssertNil(mac.app.willGo())
  }

  func testASignatureThatIsNotValidIsSaid() throws {
    XCTAssertNil(AppPlace(bundle: "/System/Applications/Calculator.app").signatureProblem())
    XCTAssertNotNil(AppPlace(bundle: "/System/Applications/Calculator.app").signerProblem(), "it is Apple's, and this is not")
    let mac = try MadeUpMac()
    let app = mac.app
    XCTAssertNotNil(app.signatureProblem())
    // What only `--strict` refuses.
    try FileManager.default.removeItem(atPath: "\(app.bundle)/Contents")
    try FileManager.default.createDirectory(atPath: "\(app.bundle)/Contents/MacOS", withIntermediateDirectories: true)
    try FileManager.default.copyItem(atPath: "/bin/sleep", toPath: "\(app.bundle)/Contents/MacOS/Explosive Sandbox")
    let sign = ["/usr/bin/codesign", "-f", "-s", "-", app.bundle]
    XCTAssertEqual(Program.ask(sign[0], Array(sign.dropFirst()), environment: [:], within: 20)?.status, 0)
    XCTAssertNil(app.signatureProblem())
    XCTAssertEqual(
      Program.ask(
        "/usr/bin/xattr", ["-w", "com.apple.ResourceFork", "x", "\(app.bundle)/Contents/MacOS/Explosive Sandbox"],
        environment: [:], within: 20)?.status, 0)
    XCTAssertNotNil(app.signatureProblem())
    withExtendedLifetime(mac) {}
  }

  func testADiskImageIsNoPlaceEvenWhenItCanBeWritten() throws {
    let mac = try MadeUpMac()
    let (image, mount) = ("\(mac.root)/a.dmg", "\(mac.root)/mount")
    func hdiutil(_ arguments: String...) -> Int32? {
      Program.ask("/usr/bin/hdiutil", arguments, environment: Program.environment(home: NSHomeDirectory()), within: 60)?.status
    }
    guard hdiutil("create", "-size", "2m", "-fs", "HFS+", "-volname", "es-test", "-quiet", image) == 0,
      hdiutil("attach", image, "-nobrowse", "-mountpoint", mount, "-quiet") == 0
    else { throw XCTSkip("needs hdiutil") }
    defer { _ = hdiutil("detach", mount, "-force", "-quiet") }
    XCTAssertTrue(FileManager.default.createFile(atPath: "\(mount)/x", contents: Data()))
    XCTAssertNotNil(AppPlace(bundle: mount).willGo())
  }

  func testWhatIsThereAtTheLinkIsLeftUnlessItIsALinkToTheCommand() async throws {
    for (what, target, isLeft) in [
      ("a file", nil, true), ("a link to another program", "/usr/bin/true", true),
      ("one that is not absolute", "X.app/Contents/MacOS/explosive-sandbox", true),
      ("the app at another place", "/x/Explosive Sandbox.app/Contents/MacOS/explosive-sandbox", false),
    ] as [(String, String?, Bool)] {
      let mac = try MadeUpMac()
      if let target {
        try FileManager.default.createSymbolicLink(atPath: mac.link, withDestinationPath: target)
      } else {
        try mac.write("home/.local/bin/explosive-sandbox", "mine")
      }
      let model = mac.model()
      await model.look()
      await model.connect()
      XCTAssertTrue(model.isConnected, failure(model))
      let now = try? FileManager.default.destinationOfSymbolicLink(atPath: mac.link)
      XCTAssertEqual(now, isLeft ? target : mac.app.command, what)
      if isLeft { XCTAssertTrue(model.server.hasPrefix("'\(mac.app.command)'"), "the command that works is shown") }
    }
  }

  func testAChangeBetweenTheListAndTheClickIsShownFirst() async throws {
    let mac = try MadeUpMac()
    let model = mac.model()
    await model.look()
    try mac.installOld(["secure": "true"])
    await model.connect()
    XCTAssertTrue(model.hasChanged)
    XCTAssertEqual(mac.changes, [])
    XCTAssertEqual(states(model)[3], .ahead)
    await model.connect()
    XCTAssertTrue(model.isConnected, failure(model))
    XCTAssertFalse(model.hasChanged)
  }

  func testNoClaudeOrAnOldOneStopsItUntilAnotherIsChosen() async throws {
    let mac = try MadeUpMac()
    try FileManager.default.moveItem(atPath: "\(mac.home)/.local/bin/claude", toPath: "\(mac.root)/mine")
    let model = mac.model()
    await model.look()
    XCTAssertEqual(model.state, .stopped(.noClaude))
    XCTAssertEqual(model.byHand.count, 2)
    XCTAssertTrue(model.byHand[0].hasSuffix("'\(mac.app.marketplace)'"), "the name of the app has a space")
    await model.choose("\(mac.root)/mine")
    XCTAssertTrue(model.canConnect)
    let next = mac.model()
    await next.look()
    XCTAssertTrue(next.canConnect, "the choice is kept")
    try mac.fault("version", "hello")
    await next.look()
    guard case .stopped(.notClaude(let reason)) = next.state else { return XCTFail(failure(next)) }
    XCTAssertTrue(reason.contains("hello"))
    try mac.fault("version", "2.1.353 (Claude Code)")
    await next.look()
    XCTAssertTrue(failure(next).contains("2.1.354"))
    XCTAssertFalse(next.canConnect)
  }

  func testQuittingAsksForEachThingThatIsLost() {
    XCTAssertEqual(QuitQuestion.all(isConnecting: false, isEdited: false), [])
    XCTAssertEqual(QuitQuestion.all(isConnecting: true, isEdited: true), [.connecting, .edits])
    XCTAssertEqual(QuitQuestion.all(isConnecting: false, isEdited: true), [.edits])
    XCTAssertTrue(QuitQuestion.connecting.detail.contains("`secure`"))
  }

  /// Class: whose launchers a run uses. The app's own serve the usual data folder alone, and there `setup` leaves none.
  func testOnlyTheUsualDataFolderNeedsNoLaunchersOfItsOwn() async throws {
    let mac = try MadeUpMac()
    func needsSetup() async throws -> Bool {
      let model = mac.model()
      await model.look()
      return try XCTUnwrap(model.findings, failure(model)).needs(.setup)
    }
    let usual = "\(mac.home)/Library/Application Support/explosive-sandbox"
    mac.dataDir = usual
    var isNeeded = try await needsSetup()
    XCTAssertTrue(isNeeded, "there is no policy")
    try mac.write("home/Library/Application Support/explosive-sandbox/policy.json", "{}")
    isNeeded = try await needsSetup()
    XCTAssertFalse(isNeeded)
    // A link to it, or from it, is another place to what the launchers are signed for only when it leads away.
    let other = "\(mac.root)/other"
    try FileManager.default.moveItem(atPath: usual, toPath: other)
    try FileManager.default.createSymbolicLink(atPath: usual, withDestinationPath: other)
    isNeeded = try await needsSetup()
    XCTAssertTrue(isNeeded, "a link leads away")
    mac.dataDir = other
    isNeeded = try await needsSetup()
    XCTAssertTrue(isNeeded)
    // As now: signed there, and again for another version of the app.
    try mac.write("other/launchers/offline", "signed")
    mac.preferences.set(mac.app.launchers as Any, forKey: "setUpLaunchers")
    isNeeded = try await needsSetup()
    XCTAssertFalse(isNeeded)
    try mac.write("Applications/Explosive Sandbox.app/Contents/Helpers/launchers/offline", "two")
    isNeeded = try await needsSetup()
    XCTAssertTrue(isNeeded, "of another version")
  }

  func testASetupThatFailsStopsWithItsReason() async throws {
    let mac = try MadeUpMac()
    try mac.fault("setup")
    let model = mac.model()
    await model.look()
    await model.connect()
    XCTAssertEqual(failure(model), "policy x: denied")
    XCTAssertEqual(states(model).last, .ahead, "the link was not made")
    XCTAssertFalse(model.isConnected)
  }
}
