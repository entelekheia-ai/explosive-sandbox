// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import XCTest

@testable import SandboxKit

/// Connecting the Release app of `apps/macos/build` over the real `claude` and the plugin of the tag `v0.2.0`. It works in
/// the folder that SANDBOX_TEST_CLAUDE names, with a configuration, a home and a data directory for each case, and is
/// skipped without one: no case may reach the user's own configuration.
@MainActor final class ConnectAcceptanceTests: XCTestCase {
  private var root = ""
  private var repository = ""
  private var app = AppPlace(bundle: "")
  private var data = ""
  private let preferences = Preferences()

  private var configuration: String { "\(root)/configuration" }
  private var home: String { "\(root)/home" }

  override func setUp() async throws {
    guard let folder = ProcessInfo.processInfo.environment["SANDBOX_TEST_CLAUDE"], folder.hasPrefix("/") else {
      throw XCTSkip("needs SANDBOX_TEST_CLAUDE=<folder>")
    }
    var path = URL(fileURLWithPath: #filePath)
    for _ in 0..<6 { path.deleteLastPathComponent() }
    repository = path.path
    root = "\(folder)/\(UUID().uuidString)"
    data = "\(root)/data"
    app = AppPlace(bundle: "\(root)/Applications/Explosive Sandbox.app")
    for name in ["configuration", "home", "Applications", "Elsewhere", "old/.claude-plugin", "old/plugin", "old/other/.claude-plugin"] {
      try FileManager.default.createDirectory(atPath: "\(root)/\(name)", withIntermediateDirectories: true)
    }
    try FileManager.default.copyItem(
      atPath: "\(repository)/apps/macos/build/Build/Products/Release/Explosive Sandbox.app", toPath: app.bundle)
  }

  override func tearDown() async throws {
    if !root.isEmpty { try? FileManager.default.removeItem(atPath: root) }
  }

  private func claude() throws -> ClaudeCode {
    let usual = FileManager.default.homeDirectoryForCurrentUser.path
    let program = try XCTUnwrap(ClaudeCode.find(chosen: nil, places: ClaudeCode.places(home: usual)))
    return ClaudeCode(program: program, home: home, configuration: configuration)
  }

  private func model(program: String? = nil) throws -> ConnectModel {
    let app = app
    let program = try program ?? claude().program
    return ConnectModel(
      .success(
        Connector(
          app: app, home: home, configuration: configuration, dataDir: data, places: [program],
          refusal: { app.willGo() ?? app.signatureProblem() })), preferences: preferences)
  }

  private func connect() async throws -> ConnectModel {
    let model = try model()
    await model.look()
    await model.connect()
    return model
  }

  private func failure(_ model: ConnectModel) -> String { "\(model.state)" }

  private func settings() throws -> JSON {
    try XCTUnwrap(JSON(text: String(contentsOfFile: "\(configuration)/settings.json", encoding: .utf8)))
  }

  /// The public marketplace as it is, made here: the plugin of 0.2.0 and another.
  private func installOld(_ options: [String: String]) throws {
    try shell(#"git -C "$1" archive v0.2.0 .claude-plugin hooks commands bin | tar -xC "$2""#, repository, "\(root)/old/plugin")
    for (path, text) in [
      (
        "old/.claude-plugin/marketplace.json",
        #"{"name":"entelekheia","owner":{"name":"x"},"plugins":[{"name":"explosive-sandbox","source":"./plugin"},{"name":"other-plugin","source":"./other"}]}"#
      ), ("old/other/.claude-plugin/plugin.json", #"{"name":"other-plugin","version":"1.0.0"}"#),
    ] { try Data(text.utf8).write(to: URL(fileURLWithPath: "\(root)/\(path)")) }
    let claude = try claude()
    try claude.addMarketplace("\(root)/old")
    try claude.install(ClaudeCode.oldPlugin, options: options)
    try claude.install("other-plugin@entelekheia", options: [:])
  }

  private func shell(_ script: String, _ arguments: String...) throws {
    let shell = Process()
    shell.executableURL = URL(fileURLWithPath: "/bin/sh")
    shell.arguments = ["-c", script, "sh"] + arguments
    try shell.run()
    shell.waitUntilExit()
    XCTAssertEqual(shell.terminationStatus, 0, script)
  }

  /// Puts the notice that is at the root of this repository in the place of 0.2.0, as its marketplace will, and updates the plugin to it. Gives
  /// what `claude` then lists.
  private func updateToTheNotice() throws -> String {
    let folder = "\(root)/old/plugin"
    // A later version, or there is nothing to update to.
    try shell(
      #"rm -rf "$2" && mkdir "$2" && cp -R "$1/.claude-plugin" "$1/hooks" "$2" && sed -i '' 's/"version": "[^"]*"/"version": "0.9.9"/' "$2/.claude-plugin/plugin.json""#,
      repository, folder)
    func tell(_ arguments: String...) throws -> String {
      var environment = Program.environment(home: home)
      environment["CLAUDE_CONFIG_DIR"] = configuration
      let answer = Program.ask(try claude().program, ["plugin"] + arguments, environment: environment, in: home, within: 60, errors: .withOutput)
      let said = String(decoding: answer?.output ?? Data(), as: UTF8.self)
      XCTAssertEqual(answer?.status, 0, said)
      return said
    }
    _ = try tell("marketplace", "update", "entelekheia")
    _ = try tell("update", ClaudeCode.oldPlugin, "--scope", "user")
    return try tell("list", "--json")
  }

  private func plugin(_ id: String) throws -> ClaudeCode.Installed? { try claude().plugins().first { $0.id == id } }

  private func codesignAccepts(line: UInt = #line) {
    let answer = Program.ask(
      "/usr/bin/codesign", ["--verify", "--deep", "--strict", app.bundle], environment: [:], within: 60, errors: .apart)
    XCTAssertEqual(answer?.status, 0, String(decoding: answer?.errors ?? Data(), as: UTF8.self), line: line)
  }

  func testVersion020WithItsOptionsConnectsAndIsThenMoved() async throws {
    try installOld(["secure": "true", "container_service": "refuse"])
    // The policy as 0.2.0 leaves it, with a start allowed.
    _ = Program.ask(app.command, ["--data", data, "setup"], environment: Program.environment(home: home), within: 120)
    let path = "\(data)/policy.json"
    let written = try String(contentsOfFile: path, encoding: .utf8)
    let policy = written.replacingOccurrences(of: #""containerService": "refuse""#, with: #""containerService": "start""#)
    XCTAssertNotEqual(policy, written)
    try Data(policy.utf8).write(to: URL(fileURLWithPath: path))
    try FileManager.default.createDirectory(atPath: "\(data)/journal", withIntermediateDirectories: true)
    try Data("{}\n".utf8).write(to: URL(fileURLWithPath: "\(data)/journal/runs.jsonl"))

    let model = try await connect()
    XCTAssertTrue(model.isConnected, failure(model))
    XCTAssertEqual(try claude().options(of: ClaudeCode.plugin, ["secure": ["true"]])["secure"], .init(value: "true", isSet: true))
    XCTAssertNil(try plugin(ClaudeCode.oldPlugin))
    XCTAssertEqual(try plugin("other-plugin@entelekheia")?.enabled, true)
    XCTAssertNil(try plugin("other-plugin@entelekheia")?.errors)
    XCTAssertEqual(try claude().marketplaces().map(\.name), ["entelekheia", ClaudeCode.marketplace])
    var expected = try XCTUnwrap(JSON(text: policy))
    expected[["containerService"]] = .string("refuse")
    XCTAssertEqual(JSON(text: try String(contentsOfFile: path, encoding: .utf8)), expected)
    XCTAssertEqual(try String(contentsOfFile: "\(data)/journal/runs.jsonl", encoding: .utf8), "{}\n")
    // The link is the command.
    let link = "\(home)/.local/bin/explosive-sandbox"
    XCTAssertEqual(Program.ask(link, ["--version"], environment: [:], within: 20)?.status, 0)
    codesignAccepts()

    // Connected already: nothing changes.
    let before = try settings()
    let again = try await connect()
    XCTAssertTrue(again.isConnected)
    guard case .steps(let rows) = again.state else { return XCTFail(failure(again)) }
    XCTAssertEqual(rows.map(\.state), Array(repeating: .needless, count: 6))
    XCTAssertEqual(try settings(), before)

    let elsewhere = AppPlace(bundle: "\(root)/Elsewhere/Explosive Sandbox.app")
    try FileManager.default.moveItem(atPath: app.bundle, toPath: elsewhere.bundle)
    app = elsewhere
    XCTAssertNotNil(try plugin(ClaudeCode.plugin)?.errors, "it does not load from where the app was")
    let moved = try self.model()
    await moved.start()
    XCTAssertEqual(moved.offer, .moved)
    await moved.look()
    await moved.connect()
    XCTAssertTrue(moved.isConnected, failure(moved))
    XCTAssertNil(try plugin(ClaudeCode.plugin)?.errors)
    XCTAssertEqual(try claude().options(of: ClaudeCode.plugin, ["secure": ["true"]])["secure"]?.value, "true")
    XCTAssertEqual(Program.ask(link, ["--version"], environment: [:], within: 20)?.status, 0)
    codesignAccepts()
  }

  /// Who had 0.2.0 and updated it before opening the app has the notice in its place, which keeps both options for Connect.
  func testVersion020ThatWasUpdatedToTheNoticeGivesItsOptions() async throws {
    try installOld(["secure": "true", "container_service": "refuse"])
    let listed = try updateToTheNotice()
    XCTAssertTrue(listed.contains("0.9.9"), listed)
    let both = ["secure": ["true", "false"], "container_service": ["refuse", "start"]]
    XCTAssertEqual(
      try claude().options(of: ClaudeCode.oldPlugin, both),
      ["secure": .init(value: "true", isSet: true), "container_service": .init(value: "refuse", isSet: true)])
    _ = Program.ask(app.command, ["--data", data, "setup"], environment: Program.environment(home: home), within: 120)
    let path = "\(data)/policy.json"
    let written = try String(contentsOfFile: path, encoding: .utf8)
    try Data(written.replacingOccurrences(of: #""containerService": "refuse""#, with: #""containerService": "start""#).utf8)
      .write(to: URL(fileURLWithPath: path))

    let model = try await connect()
    XCTAssertTrue(model.isConnected, failure(model))
    XCTAssertEqual(try claude().options(of: ClaudeCode.plugin, ["secure": ["true"]])["secure"], .init(value: "true", isSet: true))
    XCTAssertEqual(JSON(text: try String(contentsOfFile: path, encoding: .utf8)), JSON(text: written))
    XCTAssertNil(try plugin(ClaudeCode.oldPlugin))
    XCTAssertEqual(try plugin("other-plugin@entelekheia")?.enabled, true)
  }

  func testAMacWithNothingConnects() async throws {
    let model = try await connect()
    XCTAssertTrue(model.isConnected, failure(model))
    XCTAssertEqual(try claude().options(of: ClaudeCode.plugin, ["secure": ["false"]])["secure"], .init(value: "false", isSet: false))
    XCTAssertTrue(FileManager.default.fileExists(atPath: "\(data)/policy.json"))
    codesignAccepts()
  }

  /// `claude` prints the default for a value it does not take, and leaves out an option the manifest does not declare.
  func testAnOptionThatCannotBeReadKeepsTheOldPlugin() async throws {
    try installOld(["secure": "true", "container_service": "start"])
    let options = ["pluginConfigs", ClaudeCode.oldPlugin, "options", "secure"]
    let path = "\(configuration)/settings.json"
    let good = try String(contentsOfFile: path, encoding: .utf8)
    var bad = try settings()
    bad[options] = .bool(true)
    try Data(bad.text.utf8).write(to: URL(fileURLWithPath: path))
    let wrong = try await connect()
    guard case .stopped(.failed(let reason)) = wrong.state else { return XCTFail(failure(wrong)) }
    XCTAssertTrue(reason.contains("secure"))
    XCTAssertEqual(try settings(), bad)
    XCTAssertNotNil(try plugin(ClaudeCode.oldPlugin))

    try Data(good.utf8).write(to: URL(fileURLWithPath: path))
    let manifest = "\(root)/old/plugin/.claude-plugin/plugin.json"
    let declared = try String(contentsOfFile: manifest, encoding: .utf8)
    try Data(declared.replacingOccurrences(of: #""secure": {"#, with: #""another": {"#).replacingOccurrences(of: "user_config.secure", with: "user_config.another").utf8)
      .write(to: URL(fileURLWithPath: manifest))
    let hidden = try await connect()
    guard case .stopped(.failed) = hidden.state else { return XCTFail(failure(hidden)) }
    XCTAssertEqual(JSON(text: good), try settings())

    // With both as they were it goes on.
    try Data(declared.utf8).write(to: URL(fileURLWithPath: manifest))
    let right = try await connect()
    XCTAssertTrue(right.isConnected, failure(right))
    XCTAssertEqual(try claude().options(of: ClaudeCode.plugin, ["secure": ["true"]])["secure"]?.value, "true")
  }

  /// Two real runs in containers, one at work and one that waits: what they use is seen only with a surface open, and the
  /// app's command ends both. Needs the container system with `alpine`.
  func testWhatRunsUseIsSeenAndTheyAreStopped() async throws {
    let (command, data) = (app.command, data)
    guard ContainerProgram.systemState() == .running, ContainerProgram.images()?.has("alpine") == true else {
      throw XCTSkip("needs the container system and alpine")
    }
    _ = Program.ask(app.command, ["--data", data, "setup"], environment: Program.environment(home: home), within: 120)
    let policy = PolicyModel(dataDir: data)
    await policy.refresh()
    policy.edit { $0.setMostAtOnce(1) }
    await within(2, for: "the check") { policy.canSave }
    await policy.save()
    XCTAssertFalse(policy.isEdited, policy.refusal ?? "")
    var runs: [Process] = []
    defer { runs.forEach { $0.terminate() } }
    func start() throws {
      let run = Process()
      run.executableURL = URL(fileURLWithPath: app.command)
      run.arguments = ["--data", data, "run", "--spec", "-"]
      let input = Pipe()
      run.standardInput = input
      run.standardOutput = FileHandle.nullDevice
      try run.run()
      input.fileHandleForWriting.write(Data(#"{"argv":["sleep","60"],"files":{"a":"b"}}"#.utf8))
      try input.fileHandleForWriting.close()
      runs.append(run)
    }
    let queue = QueueModel(dataDir: data)
    queue.start()
    func status() -> Status? { if case .current(let status) = queue.state { return status } else { return nil } }
    try start()
    await within(20, for: "the first at work") { status()?.holders.first?.startedAt != nil }
    try start()
    await within(20, for: "the second waiting") { status()?.waiters.first?.localName != nil }
    try await Task.sleep(nanoseconds: 5_000_000_000)
    let seen = queue.state
    try await Task.sleep(nanoseconds: 3_000_000_000)
    XCTAssertEqual(queue.state, seen, "with nothing open no sample is read")
    queue.setOpen(.menu, true)
    let took = await within(5, for: "a sample") { status()?.holders.first?.usage != nil }
    let now = try XCTUnwrap(status())
    print("a sample after \(took) s: \(Shown.inUse(now.holders)) of \(Shown.reserved(now)) MiB reserved; \(Shown.mac(now.machine))")
    XCTAssertEqual(now.waiters.first?.waitsFor, .slot)
    XCTAssertEqual(Shown.reserved(now), now.budget.heldMib + 128)
    let first = now.holders.first?.usage?.at
    await within(5, for: "the next sample") { status()?.holders.first?.usage?.at != first }

    let stopper = StopModel { StopModel.stop($0, command, dataDir: data) }
    for name in [now.waiters[0].localName!, now.holders[0].localName!] {
      stopper.ask(name)
      await stopper.confirm(name)
      XCTAssertEqual(stopper.states, [:])
    }
    await within(5, for: "both recorded") { status()?.recent.count == 2 }
    XCTAssertEqual(status()?.recent.map(\.verdict), ["interrupted", "refused"])
    XCTAssertEqual(status()?.holders, [])
  }

  /// The real `claude`, given a value it does not take, so that it installs the plugin without its options and says so.
  private func claudeThatMissesSecure() throws -> String {
    let program = "\(root)/claude"
    let script = """
      #!/bin/sh
      for a in "$@"; do shift; [ "$a" = secure=true ] && a=secure=maybe; set -- "$@" "$a"; done
      exec '\(try claude().program)' "$@"
      """
    XCTAssertTrue(
      FileManager.default.createFile(atPath: program, contents: Data(script.utf8), attributes: [.posixPermissions: 0o755]))
    return program
  }

  func testAPluginThatDidNotGetItsOptionsIsTakenOutAgain() async throws {
    try installOld(["secure": "true"])
    let model = try model(program: try claudeThatMissesSecure())
    await model.look()
    await model.connect()
    XCTAssertTrue(failure(model).contains("was taken out again"), failure(model))
    XCTAssertNil(try plugin(ClaudeCode.plugin))
    XCTAssertEqual(try claude().options(of: ClaudeCode.oldPlugin, ["secure": ["true"]])["secure"]?.value, "true")
    let right = try await connect()
    XCTAssertTrue(right.isConnected, failure(right))
    XCTAssertEqual(try claude().options(of: ClaudeCode.plugin, ["secure": ["true"]])["secure"]?.value, "true")
  }

  /// The same with the plugin there before, turned off by its user.
  func testAPluginThatWasThereIsPutBackAsItWas() async throws {
    let first = try await connect()
    XCTAssertTrue(first.isConnected, failure(first))
    try claude().install(ClaudeCode.plugin, options: ["secure": "false"])
    try claude().disable(ClaudeCode.plugin)
    XCTAssertEqual(try plugin(ClaudeCode.plugin)?.enabled, false)
    try installOld(["secure": "true"])
    let model = try model(program: try claudeThatMissesSecure())
    await model.look()
    await model.connect()
    XCTAssertTrue(failure(model).contains("turned off, as before, and secure is off, as before"), failure(model))
    XCTAssertEqual(try plugin(ClaudeCode.plugin)?.enabled, false)
    XCTAssertEqual(try claude().options(of: ClaudeCode.plugin, ["secure": ["false"]])["secure"]?.value, "false")
    XCTAssertNotNil(try plugin(ClaudeCode.oldPlugin))
  }

  func testABundleThatWasChangedIsRefused() async throws {
    try Data("x".utf8).write(to: URL(fileURLWithPath: "\(app.marketplace)/explosive-sandbox/hooks/program.ts"))
    let model = try model()
    await model.look()
    guard case .stopped(.app(let reason)) = model.state else { return XCTFail(failure(model)) }
    XCTAssertTrue(reason.contains("signature"))
  }
}
