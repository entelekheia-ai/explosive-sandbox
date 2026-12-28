// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import Foundation

/// A step of connecting, in the order they are done.
public enum ConnectStep: CaseIterable, Equatable, Sendable {
  case marketplace, policy, plugin, oldPlugin, setup, link
}

/// Why there is nothing to connect with. Every reason is text to show through `Shown.plain`.
public enum ConnectStop: Error, Equatable, Sendable {
  /// The app cannot be registered from where it is, or as it is.
  case app(String)
  case noClaude
  /// The program that is there did not answer as `claude`.
  case notClaude(String)
  case failed(String)
}

/// What was found on this Mac, on which the steps depend.
public struct ConnectFindings: Equatable, Sendable {
  /// The options of the plugin before the app.
  struct Old: Equatable, Sendable {
    let secure: ClaudeCode.Option
    let containerService: ClaudeCode.Option
  }

  enum Registered: Equatable, Sendable {
    case nowhere
    case here
    /// At a folder, or from somewhere that is none.
    case elsewhere(String?)
  }

  enum Plugin: Equatable, Sendable {
    case absent
    /// It is turned off, does not load, or its options cannot be read before its marketplace is there.
    case broken
    case whole(secure: ClaudeCode.Option)
  }

  public let version: String
  let program: String
  let registered: Registered
  let plugin: Plugin
  /// Nothing when it is not installed for the user.
  let old: Old?
  /// The projects the old plugin is installed for, which stay as they are.
  public let oldProjects: [String]
  /// Whether the policy lets a run start the container system.
  let policyStarts: Bool
  let isSetUp: Bool
  let link: CommandLink.State
  /// Rules that name the old tools; nothing when the settings cannot be read.
  public let oldRules: [OldRule]?

  /// What `secure` is to be: on when either plugin has it on.
  var secure: ClaudeCode.Option? {
    if case .whole(let mine) = plugin { return Self.stricter(old?.secure, mine) }
    return old?.secure
  }

  static func stricter(_ one: ClaudeCode.Option?, _ other: ClaudeCode.Option?) -> ClaudeCode.Option? {
    [one, other].compactMap { $0 }.first { $0.value == "true" } ?? one ?? other
  }

  func needs(_ step: ConnectStep) -> Bool {
    switch step {
    case .marketplace: return registered != .here
    case .plugin:
      // One that loads from another copy of the app is not looked at further.
      guard registered == .here, case .whole(let mine) = plugin else { return true }
      return mine.value != secure?.value
    case .policy: return old?.containerService.value == "refuse" && policyStarts
    case .oldPlugin: return old != nil
    case .setup: return !isSetUp
    case .link: return link != .ours && link != .foreign
    }
  }

  /// What the step will do, or why it has nothing to do.
  func words(_ step: ConnectStep) -> String {
    switch step {
    case .marketplace:
      switch registered {
      case .nowhere: return "It is a folder in the app, so an update of the app updates the plugin."
      case .here: return "Already there."
      case .elsewhere(let path): return "It is registered at \(path ?? "another place"), and will point to this app."
      }
    case .plugin:
      if !needs(step) { return "Already installed, with secure \(secure?.value == "true" ? "on" : "off")." }
      switch secure?.value {
      case "true"?: return "With secure on, as you have it: no text of a run is kept on the disk."
      case nil where plugin == .broken: return "It is there and does not load. Its options are kept."
      case nil: return "With its default options: commands and what they print are kept in the journal."
      default: return "With secure off, as you have it: commands and what they print are kept in the journal."
      }
    case .policy:
      return needs(step)
        ? "Your old plugin does not let a run start the container system, and the policy does. The policy will refuse it too."
        : "Nothing to change."
    case .oldPlugin:
      return old == nil
        ? "There is none." : "After its options were read back from the new one. Other plugins from its marketplace stay."
    case .setup:
      return isSetUp
        ? "Already done." : "The data folder, a policy if there is none, and the launchers of native runs. Nothing is downloaded."
    case .link:
      switch link {
      case .absent: return "A link at ~/.local/bin/explosive-sandbox."
      case .ours: return "Already there."
      case .toAnother(let target): return "~/.local/bin/explosive-sandbox leads to \(target), and will lead to this app."
      case .foreign: return "Something else is at ~/.local/bin/explosive-sandbox. It is left as it is."
      }
    }
  }
}

/// Looks at one Mac, and does the steps on it. Every call blocks.
struct Connector: Sendable {
  let app: AppPlace
  let home: String
  /// The folder of Claude Code's configuration, when it is not the usual one.
  var configuration: String? = nil
  /// The absolute path of the data directory.
  let dataDir: String
  /// Where `claude` is looked for.
  let places: [String]
  /// Why the app cannot be registered from where it is, or as it is.
  let refusal: @Sendable () -> String?

  private var settings: String { "\(configuration ?? "\(home)/.claude")/settings.json" }
  private var policy: PolicyModel.Core { PolicyModel.core("\(dataDir)/policy.json") }
  private var linked: CommandLink { CommandLink(home: home, command: app.command) }

  /// What another harness starts to get the tools over MCP.
  func server() -> [String] { [linked.state() == .ours ? linked.path : app.command, "mcp"] }

  /// The two commands that connect with no `claude` at hand. They carry no option over.
  func byHand() -> [String] {
    [
      ["claude", "plugin", "marketplace", "add", app.marketplace],
      ["claude", "plugin", "install", ClaudeCode.plugin, "--scope", "user"],
    ].map(Shown.command)
  }

  private func claude(_ chosen: String?) throws -> ClaudeCode {
    guard let program = ClaudeCode.find(chosen: chosen, places: places) else { throw ConnectStop.noClaude }
    return ClaudeCode(program: program, home: home, configuration: configuration)
  }

  /// What is there. Changes nothing. `setUpWith` are the launchers of the last setup.
  func look(chosen: String?, setUpWith: String?) throws -> ConnectFindings {
    if let refusal = refusal() { throw ConnectStop.app(refusal) }
    let claude = try claude(chosen)
    let version: String
    do {
      version = try claude.version()
    } catch let old as ClaudeCode.TooOld {
      throw ConnectStop.failed(old.reason)
    } catch let failure as ClaudeCode.Failure {
      throw ConnectStop.notClaude(failure.reason)
    }
    let registered = try registered(claude)
    let plugins = try claude.plugins()
    let old = try oldOptions(claude, plugins)
    let projects = plugins.filter { $0.id == ClaudeCode.oldPlugin && $0.scope != "user" }
    let plugin = try plugin(claude, plugins, isHere: registered == .here)
    if old == nil, plugin == .absent, let project = projects.first {
      throw ConnectStop.failed(
        "The old plugin is installed only for a project, \(project.projectPath ?? "with no name"), and its options can be "
          + "read only there. In that folder, look at secure in `claude plugin configure \(ClaudeCode.oldPlugin) --json`, "
          + "and remove the plugin with `claude plugin uninstall \(ClaudeCode.oldPlugin) --scope \(project.scope ?? "project")`. "
          + "Then try again. If secure was true, turn it on again in the new plugin with `/plugin`: it is not taken over."
      )
    }
    return ConnectFindings(
      version: version, program: claude.program, registered: registered, plugin: plugin, old: old,
      oldProjects: projects.map { $0.projectPath ?? "another scope" },
      policyStarts: old == nil ? false : try policyStarts(), isSetUp: isSetUp(with: setUpWith), link: linked.state(),
      oldRules: OldRule.all(in: settings))
  }

  /// Where the marketplace of the app's name is registered.
  func registered(chosen: String?) throws -> ConnectFindings.Registered { try registered(try claude(chosen)) }

  private func registered(_ claude: ClaudeCode) throws -> ConnectFindings.Registered {
    guard let there = try claude.marketplaces().first(where: { $0.name == ClaudeCode.marketplace }) else { return .nowhere }
    guard let path = there.path else { return .elsewhere(nil) }
    return isSame(path, app.marketplace) ? .here : .elsewhere(path)
  }

  private func isSame(_ one: String, _ other: String) -> Bool { (realPath(one) ?? one) == (realPath(other) ?? other) }

  private func installed(_ id: String, _ plugins: [ClaudeCode.Installed]) -> ClaudeCode.Installed? {
    plugins.first { $0.id == id && $0.scope == "user" }
  }

  private static let onOrOff = ["true", "false"]

  private func secure(_ claude: ClaudeCode) throws -> ClaudeCode.Option {
    try claude.options(of: ClaudeCode.plugin, ["secure": Self.onOrOff])["secure"]!
  }

  private func oldOptions(_ claude: ClaudeCode, _ plugins: [ClaudeCode.Installed]) throws -> ConnectFindings.Old? {
    guard installed(ClaudeCode.oldPlugin, plugins) != nil else { return nil }
    let options = try claude.options(
      of: ClaudeCode.oldPlugin, ["secure": Self.onOrOff, "container_service": ["refuse", "start"]])
    return .init(secure: options["secure"]!, containerService: options["container_service"]!)
  }

  private func plugin(
    _ claude: ClaudeCode, _ plugins: [ClaudeCode.Installed], isHere: Bool
  ) throws -> ConnectFindings.Plugin {
    guard let installed = installed(ClaudeCode.plugin, plugins) else { return .absent }
    // `claude` knows nothing of its options while it does not find its folder.
    guard isHere else { return (try? secure(claude)).map { .whole(secure: $0) } ?? .broken }
    guard loads(installed) else { return .broken }
    return .whole(secure: try secure(claude))
  }

  private func loads(_ plugin: ClaudeCode.Installed) -> Bool {
    plugin.enabled == true && plugin.errors?.isEmpty != false
      && plugin.readFromFolder.map { isSame($0, "\(app.marketplace)/explosive-sandbox") } != false
  }

  private func policyStarts() throws -> Bool {
    do {
      return try PolicyModel.startsContainers(policy)
    } catch {
      throw ClaudeCode.Failure(reason: "The policy cannot be read, so it is not known what it allows. The Policy settings say why.")
    }
  }

  private func isSetUp(with launchers: String?) -> Bool {
    let signed = "\(app.bundle)/Contents/Helpers/launchers"
    let names = (try? FileManager.default.contentsOfDirectory(atPath: signed)) ?? []
    return launchers == app.launchers
      && (["policy.json"] + names.map { "launchers/\($0)" }).allSatisfy {
        FileManager.default.fileExists(atPath: "\(dataDir)/\($0)")
      }
  }

  /// Does one step from what is there now, reads it back, and gives what is still missing on this Mac for a run. Throws
  /// when it cannot, and what came before stays.
  func take(_ step: ConnectStep, _ program: String) throws -> [String] {
    let claude = ClaudeCode(program: program, home: home, configuration: configuration)
    switch step {
    case .marketplace:
      try claude.addMarketplace(app.marketplace)
      guard try registered(claude) == .here else {
        throw ClaudeCode.Failure(reason: "Claude Code did not keep the folder of the app.")
      }
    case .plugin: try install(claude)
    case .policy:
      try PolicyModel.refuseStartingContainers(policy)
      guard try !policyStarts() else { throw ClaudeCode.Failure(reason: "The policy file is as it was.") }
    case .oldPlugin: try removeOld(claude)
    case .setup: return try setup()
    case .link:
      do { try linked.make() } catch { throw ClaudeCode.Failure(reason: error.localizedDescription) }
    }
    return []
  }

  private func install(_ claude: ClaudeCode) throws {
    let plugins = try claude.plugins()
    let old = try oldOptions(claude, plugins)?.secure
    let mine = installed(ClaudeCode.plugin, plugins) == nil ? nil : try secure(claude)
    let wanted = ConnectFindings.stricter(old, mine)
    let isSaid = old?.isSet == true || mine?.isSet == true
    try claude.install(ClaudeCode.plugin, options: isSaid ? ["secure": wanted?.value ?? "false"] : [:])
    try check(claude, secure: wanted?.value ?? "false")
  }

  /// Throws unless the plugin is installed, loads from this app and has this `secure`.
  private func check(_ claude: ClaudeCode, secure wanted: String) throws {
    guard let installed = installed(ClaudeCode.plugin, try claude.plugins()) else {
      throw ClaudeCode.Failure(reason: "Claude Code does not list the plugin after installing it.")
    }
    guard loads(installed) else {
      let errors = (installed.errors ?? []).joined(separator: "; ")
      throw ClaudeCode.Failure(reason: "Claude Code does not load the plugin. \(errors)")
    }
    let secure = try secure(claude).value
    guard secure == wanted else {
      throw ClaudeCode.Failure(reason: "The option secure was to be \(wanted), and came back as \(secure).")
    }
  }

  /// Compares once more just before: with the old plugin its options go.
  private func removeOld(_ claude: ClaudeCode) throws {
    guard let old = try oldOptions(claude, try claude.plugins()) else { return }
    let wanted = ConnectFindings.stricter(old.secure, try secure(claude))?.value ?? "false"
    try check(claude, secure: wanted)
    guard try old.containerService.value == "start" || !policyStarts() else {
      throw ClaudeCode.Failure(reason: "The policy lets a run start the container system, and the old plugin does not.")
    }
    try claude.uninstall(ClaudeCode.oldPlugin)
    guard installed(ClaudeCode.oldPlugin, try claude.plugins()) == nil else {
      throw ClaudeCode.Failure(reason: "Claude Code still lists the old plugin.")
    }
    try check(claude, secure: wanted)
  }

  private func setup() throws -> [String] {
    let answer = Program.ask(
      app.command, ["--data", dataDir, "setup"], environment: Program.environment(), in: home, within: 120,
      errors: .apart)
    guard let answer else { throw ClaudeCode.Failure(reason: "The command did not start, or was not done in two minutes.") }
    let lines = String(decoding: answer.output, as: UTF8.self).split(separator: "\n").map(String.init)
    let failed = lines.filter { $0.hasPrefix("FAILED: ") }.map { String($0.dropFirst("FAILED: ".count)) }
    // What it says of the container system is what a run still needs, and no fault of the setup.
    let missing = failed.filter { line in ["container", "init image"].contains { line.hasPrefix($0) } }
    guard answer.status == 0 || !missing.isEmpty, missing.count == failed.count else {
      let errors = String(decoding: answer.errors, as: UTF8.self)
      throw ClaudeCode.Failure(reason: failed.first { !missing.contains($0) } ?? (errors.isEmpty ? "It gave no answer." : errors))
    }
    return missing
  }
}
