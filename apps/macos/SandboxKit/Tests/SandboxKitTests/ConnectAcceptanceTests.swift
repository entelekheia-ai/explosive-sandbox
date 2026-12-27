// SPDX-License-Identifier: Apache-2.0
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

  private func model() throws -> ConnectModel {
    let app = app
    return ConnectModel(
      .success(
        Connector(
          app: app, home: home, configuration: configuration, dataDir: data, places: [try claude().program],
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
    let archive = Process()
    archive.executableURL = URL(fileURLWithPath: "/bin/sh")
    archive.arguments = [
      "-c", #"git -C "$1" archive v0.2.0 .claude-plugin hooks commands bin | tar -xC "$2""#, "sh", repository, "\(root)/old/plugin",
    ]
    try archive.run()
    archive.waitUntilExit()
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

  private func plugin(_ id: String) throws -> ClaudeCode.Installed? { try claude().plugins().first { $0.id == id } }

  private func codesignAccepts(line: UInt = #line) {
    let answer = Program.ask(
      "/usr/bin/codesign", ["--verify", "--deep", "--strict", app.bundle], environment: [:], within: 60, errors: .apart)
    XCTAssertEqual(answer?.status, 0, String(decoding: answer?.errors ?? Data(), as: UTF8.self), line: line)
  }

  func testVersion020WithItsOptionsConnectsAndIsThenMoved() async throws {
    try installOld(["secure": "true", "container_service": "refuse"])
    // The policy as 0.2.0 leaves it, with a start allowed.
    _ = Program.ask(app.command, ["--data", data, "setup"], environment: Program.environment(), within: 120)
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

  func testABundleThatWasChangedIsRefused() async throws {
    try Data("x".utf8).write(to: URL(fileURLWithPath: "\(app.marketplace)/explosive-sandbox/hooks/program.ts"))
    let model = try model()
    await model.look()
    guard case .stopped(.app(let reason)) = model.state else { return XCTFail(failure(model)) }
    XCTAssertTrue(reason.contains("signature"))
  }
}
