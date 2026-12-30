// SPDX-License-Identifier: Apache-2.0
import XCTest

@testable import SandboxKit

/// What Claude Code 2.1.358 printed, with other folders in the place of the ones there, and descriptions cut.
private enum Said {
  static let marketplaces = """
    [
      {
        "name": "entelekheia",
        "source": "directory",
        "path": "/x/old",
        "installLocation": "/x/old"
      },
      {
        "name": "official",
        "source": "github",
        "repo": "someone/plugins",
        "installLocation": "/x/config/plugins/marketplaces/official"
      }
    ]
    """
  static let plugins = """
    [
      {
        "id": "explosive-sandbox@entelekheia",
        "version": "0.2.0",
        "scope": "user",
        "enabled": true,
        "installPath": "/x/config/plugins/cache/entelekheia/explosive-sandbox/0.2.0",
        "readFromFolder": "/x/old/plugin",
        "folderVersion": "0.2.0",
        "installedAt": "2026-12-27T23:24:54.638Z",
        "lastUpdated": "2026-12-27T23:24:54.638Z",
        "mcpServers": { "explosive-sandbox": { "command": "${CLAUDE_PLUGIN_ROOT}/bin/explosive-sandbox", "args": ["mcp"] } },
        "mcpServerNamespace": "explosive-sandbox",
        "projectEnabled": false,
        "hasUserConfig": true
      },
      {
        "id": "explosive-sandbox@entelekheia",
        "version": "0.2.0",
        "scope": "project",
        "enabled": false,
        "projectPath": "/x/project",
        "projectEnabled": false
      },
      {
        "id": "explosive-sandbox@entelekheia-explosive-sandbox",
        "version": "0.2.0",
        "scope": "user",
        "enabled": true,
        "installPath": "/x/config/plugins/cache/entelekheia-explosive-sandbox/explosive-sandbox/0.2.0",
        "projectEnabled": false,
        "errors": ["Marketplace entelekheia-explosive-sandbox failed to load: cache-miss"]
      },
      {
        "id": "cc-plugin-privacy@builtin",
        "version": "unknown",
        "scope": "user",
        "enabled": true,
        "hasUserConfig": true,
        "displayName": "Privacy",
        "category": "security",
        "defaultEnabled": true
      }
    ]
    """
  static func configuration(_ inputs: String, configured: String, unconfigured: String) -> String {
    """
    {
      "pluginId": "explosive-sandbox@entelekheia",
      "displayName": "explosive-sandbox",
      "schema": {
        "container_service": {
          "type": "string", "title": "Start the container system", "description": "What a run does", "default": "refuse",
          "options": ["refuse", "start"]
        },
        "secure": {
          "type": "string", "title": "Keep run text out of the journal", "description": "Every run", "default": "false",
          "options": ["false", "true"]
        }
      },
      "inputs": \(inputs),
      "choices": { "container_service": ["refuse", "start"], "secure": ["false", "true"] },
      "configured": \(configured),
      "unconfigured": \(unconfigured)
    }
    """
  }
  static let added =
    #"{"command":"marketplace-add","outcome":"ok","marketplace":"entelekheia-explosive-sandbox","message":"Successfully added marketplace: entelekheia-explosive-sandbox (declared in user settings)"}"#
  static let notAdded =
    #"{"command":"marketplace-add","outcome":"failed","message":"Path does not exist: /nope","failureCode":"invalid_source"}"#
  static let installed =
    #"{"command":"install","outcome":"ok","plugin":"explosive-sandbox@entelekheia-explosive-sandbox","scope":"user","message":"Successfully installed plugin\nConfiguration saved.","configApplied":true}"#
  static let withoutOptions =
    #"{"command":"install","outcome":"ok","scope":"user","message":"⚠ Installed, but --config not applied: --config validation failed","configApplied":false,"installedVersion":"0.2.0"}"#
  static let uninstalled =
    #"{"command":"uninstall","outcome":"ok","plugin":"explosive-sandbox@entelekheia","scope":"user","keptData":false,"message":"Successfully uninstalled plugin: explosive-sandbox (scope: user)"}"#
}

final class ClaudeCodeTests: XCTestCase {
  private var root = ""

  override func setUpWithError() throws {
    root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString).path
    try FileManager.default.createDirectory(atPath: root, withIntermediateDirectories: true)
  }

  override func tearDown() { try? FileManager.default.removeItem(atPath: root) }

  /// A `claude` that prints `said` and exits with `status`.
  private func claude(_ said: String, status: Int = 0, errors: String = "") throws -> ClaudeCode {
    let program = "\(root)/\(UUID().uuidString)"
    try Data(said.utf8).write(to: URL(fileURLWithPath: program + ".out"))
    let script = "#!/bin/sh\necho \"$*\" > '\(program).args'\necho '\(errors)' >&2\ncat '\(program).out'\nexit \(status)\n"
    FileManager.default.createFile(
      atPath: program, contents: Data(script.utf8), attributes: [.posixPermissions: 0o755])
    return ClaudeCode(program: program, home: root, seconds: 5)
  }

  private func arguments(_ claude: ClaudeCode) throws -> String {
    try String(contentsOfFile: claude.program + ".args", encoding: .utf8).trimmingCharacters(in: .newlines)
  }

  private func reason(_ work: () throws -> Void, line: UInt = #line) -> String {
    do {
      try work()
      XCTFail("it did not fail", line: line)
      return ""
    } catch {
      return (error as? ClaudeCode.Failure)?.reason ?? (error as? ClaudeCode.TooOld)?.reason ?? "\(error)"
    }
  }

  func testWhatTheRealOnePrintsIsRead() throws {
    XCTAssertEqual(
      try claude(Said.marketplaces).marketplaces(),
      [.init(name: "entelekheia", path: "/x/old"), .init(name: "official", path: nil)])
    let plugins = try claude(Said.plugins).plugins()
    XCTAssertEqual(plugins.map(\.scope), ["user", "project", "user", "user"])
    XCTAssertEqual(plugins[1].projectPath, "/x/project")
    XCTAssertEqual(plugins[2].errors?.count, 1)
    let adding = try claude(Said.added)
    try adding.addMarketplace("/x y/marketplace")
    XCTAssertEqual(try arguments(adding), "plugin marketplace add /x y/marketplace --json")
    let installing = try claude("A line before.\n" + Said.installed)
    try installing.install("a@b", options: ["secure": "true"])
    XCTAssertEqual(try arguments(installing), "plugin install a@b --scope user --config secure=true --json")
    let uninstalling = try claude(Said.uninstalled)
    try uninstalling.uninstall("a@b")
    XCTAssertEqual(try arguments(uninstalling), "plugin uninstall a@b --scope user --json")
  }

  /// Class: a value of an option that is not the one the user set. The default is printed for a value that is not taken.
  func testAnOptionIsReadOnlyWhenItIsKnownForCertain() throws {
    let names = ["secure": ["true", "false"], "container_service": ["refuse", "start"]]
    func options(_ inputs: String, _ configured: String, _ unconfigured: String) throws -> [String: ClaudeCode.Option] {
      try claude(Said.configuration(inputs, configured: configured, unconfigured: unconfigured)).options(of: "a@b", names)
    }
    let inputs = #"{"container_service": "start", "secure": "true"}"#
    XCTAssertEqual(
      try options(inputs, #"["container_service", "secure"]"#, "[]"),
      ["secure": .init(value: "true", isSet: true), "container_service": .init(value: "start", isSet: true)])
    XCTAssertEqual(
      try options(#"{"container_service": "refuse", "secure": "false"}"#, "[]", #"["container_service", "secure"]"#),
      ["secure": .init(value: "false", isSet: false), "container_service": .init(value: "refuse", isSet: false)])
    let both = #"["container_service", "secure"]"#
    for (what, inputs, configured, unconfigured) in [
      ("a stored value that is not taken", #"{"container_service": "start", "secure": "false"}"#, both, #"["secure"]"#),
      ("in neither list", inputs, #"["container_service"]"#, "[]"),
      ("no value", #"{"container_service": "start"}"#, both, "[]"),
      ("not a word", #"{"container_service": "start", "secure": true}"#, both, "[]"),
      ("an unknown word", #"{"container_service": "start", "secure": "yes"}"#, both, "[]"),
    ] {
      XCTAssertTrue(reason { _ = try options(inputs, configured, unconfigured) }.contains("secure"), what)
    }
    // What the installed manifest does not declare is left out, set or not.
    let undeclared = Said.configuration(#"{"container_service": "start"}"#, configured: #"["container_service"]"#, unconfigured: "[]")
      .replacingOccurrences(of: #""secure": {"#, with: #""another": {"#)
    XCTAssertTrue(reason { _ = try claude(undeclared).options(of: "a@b", names) }.contains("secure"))
  }

  /// Class: an answer that is no yes and is taken for one.
  func testWhatIsNotAYesIsAFailureWithItsWords() throws {
    for (said, status, errors, words) in [
      ("", 0, "", "cannot be read"), ("Done!", 0, "", "Done!"), (Said.notAdded, 1, "✘ x", "Path does not exist: /nope"),
      (Said.notAdded, 0, "", "Path does not exist: /nope"), ("", 1, "No such plugin", "No such plugin"),
      (Said.added + "\nnot this", 0, "", "not this"),
    ] {
      XCTAssertTrue(reason { try claude(said, status: status, errors: errors).addMarketplace("/x") }.contains(words), words)
    }
    XCTAssertTrue(reason { _ = try claude("[{}]").plugins() }.contains("cannot be read"))
    XCTAssertTrue(reason { _ = try claude(#"{"plugins": []}"#).plugins() }.contains("cannot be read"))
    // It succeeds without taking the options.
    XCTAssertTrue(
      reason { try claude(Said.withoutOptions).install("a@b", options: ["secure": "maybe"]) }.contains("not applied"))
    XCTAssertTrue(reason { try ClaudeCode(program: "\(root)/none", home: root).uninstall("a@b") }.contains("did not start"))
  }

  func testAnOlderVersionIsSaid() throws {
    for version in ["2.1.354", "2.1.358", "2.2.0", "10.0.0"] {
      XCTAssertEqual(try claude("\(version) (Claude Code)").version(), version)
    }
    for version in ["2.1.353", "2.0.999", "1.9.400"] {
      XCTAssertTrue(reason { _ = try claude("\(version) (Claude Code)").version() }.contains("2.1.354"))
    }
    for said in ["", "Claude", "2.1", "2..1", "v2.1.358"] {
      XCTAssertTrue(reason { _ = try claude(said).version() }.contains("cannot be read"), said)
    }
  }

  func testItIsLookedForInItsPlacesAndNeverInThePath() throws {
    let places = ClaudeCode.places(home: root)
    XCTAssertEqual(
      places, ["\(root)/.local/bin/claude", "/opt/homebrew/bin/claude", "/usr/local/bin/claude", "\(root)/.claude/local/claude"])
    let here = places.filter { $0.hasPrefix(root) }
    XCTAssertNil(ClaudeCode.find(chosen: nil, places: here))
    // A folder of its name is none.
    try FileManager.default.createDirectory(atPath: here[0], withIntermediateDirectories: true)
    try FileManager.default.createDirectory(atPath: "\(root)/.claude/local", withIntermediateDirectories: true)
    XCTAssertTrue(FileManager.default.createFile(atPath: here[1], contents: Data(), attributes: [.posixPermissions: 0o755]))
    XCTAssertEqual(ClaudeCode.find(chosen: nil, places: here), here[1])
    XCTAssertEqual(ClaudeCode.find(chosen: "/bin/echo", places: here), "/bin/echo")
    XCTAssertEqual(ClaudeCode.find(chosen: "\(root)/gone", places: here), here[1])
  }

  func testTheOldRulesAreListedWithTheirNewNames() throws {
    let path = "\(root)/settings.json"
    XCTAssertEqual(OldRule.all(in: path), [])
    let old = "mcp__plugin_explosive-sandbox_explosive-sandbox"
    let text = """
      { "permissions": {
          "allow": ["\(old)__sandbox_run", "Bash(ls)", "mcp__explosive-sandbox__sandbox_run"], "ask": ["\(old)"],
          "deny": ["\(old)__*"] },
        "hooks": { "PreToolUse": [ { "matcher": "Bash|\(old)__sandbox_(run|status)", "hooks": [] },
          { "matcher": "mcp__plugin_explosive-sandbox_.*", "hooks": [] }, { "hooks": [] } ] } }
      """
    try Data(text.utf8).write(to: URL(fileURLWithPath: path))
    XCTAssertEqual(
      OldRule.all(in: path)?.map { "\($0.kind) \($0.new ?? "-")" },
      [
        "deny mcp__explosive-sandbox__*", "ask mcp__explosive-sandbox", "allow mcp__explosive-sandbox__sandbox_run",
        "hook(\"PreToolUse\") Bash|mcp__explosive-sandbox__sandbox_(run|status)", "hook(\"PreToolUse\") -",
      ])
    XCTAssertEqual(try String(contentsOfFile: path, encoding: .utf8), text)
    // Not known is not none.
    try Data("{ not".utf8).write(to: URL(fileURLWithPath: path))
    XCTAssertNil(OldRule.all(in: path))
  }

  /// Class: a guard on the old tools that stops nothing now and is not named.
  func testAPatternThatReachesOnlyTheOldToolsIsListed() throws {
    let old = "mcp__plugin_explosive-sandbox_explosive-sandbox"
    for (matcher, isListed, new) in [
      ("mcp__plugin_.*", true, nil), ("mcp__plugin_explosive.*", true, nil), ("mcp__.*sandbox_explosive-sandbox__.*", true, nil),
      ("^mcp__plugin_", true, nil), ("\(old)__sandbox_run", true, "mcp__explosive-sandbox__sandbox_run"),
      // As a list of names it is only the old one, and as a pattern both: Claude Code decides which it is.
      ("\(old)__sandbox_run|sandbox_run", true, "mcp__explosive-sandbox__sandbox_run|sandbox_run"),
      ("\(old)__sandbox_run, Bash", true, "mcp__explosive-sandbox__sandbox_run, Bash"),
      ("", false, nil), ("*", false, nil), (".*", false, nil), ("mcp__.*", false, nil), (".*__sandbox_run", false, nil),
      ("Bash|Edit", false, nil), ("mcp__plugin_other_other__.*", false, nil), ("mcp__(plugin_)?explosive-sandbox.*", false, nil),
      ("\(old)__.*|mcp__explosive-sandbox__.*", false, nil),
      // What is no pattern is named when it is about such tools.
      ("mcp__plugin_[", true, nil), ("Bash(", false, nil),
    ] as [(String, Bool, String?)] {
      let rule = OldRule(.hook("PreToolUse"), matcher)
      XCTAssertEqual(rule != nil, isListed, matcher)
      XCTAssertEqual(rule?.new, new, matcher)
    }
    for (text, isListed) in [
      ("mcp__plugin_*", true), ("\(old)__sandbox_r*", true), (old, true), ("\(old)__*", true), ("mcp__*", false), ("\(old)__sandbox_run(*)", true),
      ("mcp__plugin_other_other", false), ("mcp__plugin_explosive-sandbox_explosive-sandbox_more", false), ("Bash(mcp *)", false),
    ] { XCTAssertEqual(OldRule(.deny, text) != nil, isListed, text) }
  }

  func testTheSessionsOfTheOldVersionAreCounted() throws {
    XCTAssertEqual(OldSessions.count(dataDir: root), 0)
    let release = "\(root)/release/.0.2.0.abc"
    try FileManager.default.createDirectory(atPath: release, withIntermediateDirectories: true)
    // It is a link to what was downloaded, as the version before the app has it.
    try FileManager.default.createSymbolicLink(atPath: "\(root)/release/0.2.0", withDestinationPath: ".0.2.0.abc")
    try FileManager.default.copyItem(atPath: "/bin/sleep", toPath: "\(release)/explosive-sandbox")
    // A copy of a program of macOS runs only with a signature of its own.
    XCTAssertEqual(
      Program.ask("/usr/bin/codesign", ["-f", "-s", "-", "\(release)/explosive-sandbox"], environment: [:], within: 20)?.status, 0)
    var sessions: [Process] = []
    defer { sessions.forEach { $0.terminate() } }
    for _ in 0..<2 {
      let session = Process()
      session.executableURL = URL(fileURLWithPath: "\(root)/release/0.2.0/explosive-sandbox")
      session.arguments = ["30"]
      try session.run()
      sessions.append(session)
    }
    XCTAssertEqual(OldSessions.count(dataDir: root), 2)
  }
}
